//! Append-only per-device collector. The FVal checkpoint commits both log offsets.
use super::*;
use mesh::message::TextRecord;
use std::{
    io::{Seek, SeekFrom},
    os::unix::fs::OpenOptionsExt,
    time::{SystemTime, UNIX_EPOCH},
};
const MAX_BYTES: u64 = 16 * 1024 * 1024;
#[derive(Default)]
struct State {
    base: String,
    fval: u64,
    text: u64,
    started: u64,
    generation: u64,
}
fn checkpoint(state: &State) -> Vec<u8> {
    let mut e = fval::wire::Encoder::to_vec();
    e.begin_tagged().unwrap();
    e.u64(1).unwrap();
    e.bytes(state.base.as_bytes()).unwrap();
    e.u64(2).unwrap();
    e.u64(state.fval).unwrap();
    e.u64(3).unwrap();
    e.u64(state.text).unwrap();
    e.u64(4).unwrap();
    e.u64(state.started).unwrap();
    e.u64(5).unwrap();
    e.u64(state.generation).unwrap();
    e.end().unwrap();
    e.finish_vec()
}
fn state(path: &Path) -> Result<State, String> {
    match fs::read(path) {
        Ok(b) => {
            let v = crate::console::decode(&b)?;
            let base = v["1"].as_str().ok_or("invalid telemetry checkpoint")?;
            if (base != "telemetry" && !base.starts_with("telemetry-"))
                || base.contains('/')
                || base.contains('\\')
            {
                return Err("invalid telemetry log path".into());
            }
            Ok(State {
                base: base.into(),
                fval: v["2"].as_u64().ok_or("invalid FVal offset")?,
                text: v["3"].as_u64().ok_or("invalid text offset")?,
                started: v["4"].as_u64().ok_or("invalid start time")?,
                generation: v["5"].as_u64().unwrap_or(0),
            })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(e.to_string()),
    }
}
fn recover(path: &Path, len: u64) -> Result<fs::File, String> {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| e.to_string())?;
    if f.metadata().map_err(|e| e.to_string())?.len() < len {
        return Err("telemetry file shorter than durable checkpoint".into());
    }
    f.set_len(len).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(len)).map_err(|e| e.to_string())?;
    Ok(f)
}
pub(super) fn dated(at: u64) -> Result<String, String> {
    let seconds: libc::time_t = at.try_into().map_err(|_| "invalid telemetry date")?;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    if unsafe { libc::gmtime_r(&seconds, tm.as_mut_ptr()) }.is_null() {
        return Err("invalid telemetry date".into());
    }
    let tm = unsafe { tm.assume_init() };
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}-{:02}-{:02}Z",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    ))
}
pub(super) fn unique_archive_base(dir: &Path, date: &str) -> String {
    let mut suffix = 0;
    loop {
        let base = if suffix == 0 {
            format!("telemetry-{date}")
        } else {
            format!("telemetry-{date}-{suffix}")
        };
        if !dir.join(format!("{base}.fval")).exists()
            && !dir.join(format!("{base}.cbor")).exists()
            && !dir.join(format!("{base}.txt")).exists()
        {
            return base;
        }
        suffix += 1;
    }
}
fn archive_legacy_cbor_pair(dir: &Path, now_secs: u64) -> Result<(), String> {
    let cbor_active = dir.join("telemetry.cbor");
    let cbor_ckpt = dir.join(".telemetry.cbor");
    let txt_active = dir.join("telemetry.txt");
    let fval_active = dir.join("telemetry.fval");
    let has_cbor = cbor_active.exists();
    let has_legacy_pair = has_cbor || (!fval_active.exists() && txt_active.exists());
    if has_legacy_pair {
        let ts = fs::metadata(&cbor_active)
            .or_else(|_| fs::metadata(&txt_active))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(now_secs);
        let date = &dated(ts)?[..10];
        let base = unique_archive_base(dir, date);
        if has_cbor {
            fs::rename(&cbor_active, dir.join(format!("{base}.cbor")))
                .map_err(|e| e.to_string())?;
        }
        if txt_active.exists() {
            fs::rename(&txt_active, dir.join(format!("{base}.txt")))
                .map_err(|e| e.to_string())?;
        }
    }
    let had_ckpt = cbor_ckpt.is_file();
    if had_ckpt {
        fs::remove_file(&cbor_ckpt).map_err(|e| e.to_string())?;
    }
    if has_legacy_pair || had_ckpt {
        fs::File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn split_legacy_cbor(body: &[u8]) -> Option<Vec<&[u8]>> {
    if body.is_empty() {
        return None;
    }
    let mut d = fval::cbor::Decoder::new(body);
    let mut chunks = Vec::new();
    while d.position() < body.len() {
        let start = d.position();
        if (body[start] >> 5) != 5 {
            return None;
        }
        d.skip()?;
        chunks.push(&body[start..d.position()]);
    }
    (!chunks.is_empty()).then_some(chunks)
}
fn is_legacy_cbor_panic(body: &[u8]) -> bool {
    let mut d = fval::cbor::Decoder::new(body);
    let Some(&first) = body.first() else {
        return false;
    };
    if first == 0xbf {
        d.set_position(1);
    } else if !matches!(d.head(), Some((5, _))) {
        return false;
    }
    d.u64() == Some(0)
        && d.u64() == Some(3)
        && d.u64() == Some(1)
        && d.bytes_or_text_ref() == Some(b"panic")
}
fn week(at: u64) -> u64 {
    (at / 86400 + 3) / 7
}
fn envelope(
    e: &mut fval::wire::Encoder<Vec<u8>>,
    status: &Status,
    source: &str,
    priority: &str,
    record_id: &str,
    time: u64,
    raw: &[u8],
    partial: bool,
    capture: &str,
    sequence: Option<u64>,
    fingerprint: &str,
    schema: &str,
    gaps: &[String],
) {
    e.begin_map().unwrap();
    e.bytes(b"observed_unix_nano").unwrap();
    e.u64(time).unwrap();
    e.bytes(b"device_id").unwrap();
    e.bytes(status.identity.id().unwrap().as_bytes()).unwrap();
    e.bytes(b"source").unwrap();
    e.bytes(source.as_bytes()).unwrap();
    e.bytes(b"priority").unwrap();
    e.bytes(priority.as_bytes()).unwrap();
    e.bytes(b"record_id").unwrap();
    e.bytes(record_id.as_bytes()).unwrap();
    e.bytes(b"images").unwrap();
    let images = serde_json::to_value(&status.images).unwrap();
    encode_json(e, &images);
    e.bytes(b"capture").unwrap();
    e.bytes(capture.as_bytes()).unwrap();
    e.bytes(b"producer_sequence").unwrap();
    if let Some(n) = sequence {
        e.u64(n).unwrap();
    } else {
        e.none().unwrap();
    }
    e.bytes(b"fingerprint").unwrap();
    e.bytes(fingerprint.as_bytes()).unwrap();
    e.bytes(b"body").unwrap();
    if partial {
        e.bytes(raw).unwrap();
    } else {
        e.raw(raw).unwrap();
    }
    e.bytes(b"schema").unwrap();
    e.bytes(schema.as_bytes()).unwrap();
    e.bytes(b"schema_gaps").unwrap();
    e.begin_list().unwrap();
    for gap in gaps {
        e.bytes(gap.as_bytes()).unwrap();
    }
    e.end().unwrap();
    e.end().unwrap();
}
// JSON is used in memory only to encode the common metadata; no JSON log/sidecar is written.
fn encode_json(e: &mut fval::wire::Encoder<Vec<u8>>, v: &serde_json::Value) {
    use serde_json::Value;
    match v {
        Value::Null => {
            e.none().unwrap();
        }
        Value::Bool(b) => {
            e.bool(*b).unwrap();
        }
        Value::Number(n) => {
            if let Some(n) = n.as_u64() {
                e.u64(n).unwrap();
            } else if let Some(n) = n.as_i64() {
                e.i64(n).unwrap();
            } else {
                e.f64(n.as_f64().unwrap()).unwrap();
            }
        }
        Value::String(s) => {
            e.bytes(s.as_bytes()).unwrap();
        }
        Value::Array(a) => {
            e.begin_list().unwrap();
            for v in a {
                encode_json(e, v);
            }
            e.end().unwrap();
        }
        Value::Object(o) => {
            e.begin_map().unwrap();
            for (k, v) in o {
                e.bytes(k.as_bytes()).unwrap();
                encode_json(e, v);
            }
            e.end().unwrap();
        }
    }
}
impl Inventory {
    pub(super) fn append_telemetry(
        &self,
        status: &Status,
        source: &str,
        body: &[u8],
        seq: Option<u64>,
        count: Option<u64>,
    ) -> Result<super::diagnostics::Archive, String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?;
        let limit = std::env::var("DMESH_TELEMETRY_MAX_BYTES")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(MAX_BYTES);
        self.append_at(status, source, body, seq, count, now, limit)
    }
    pub(super) fn append_at(
        &self,
        status: &Status,
        source: &str,
        body: &[u8],
        seq: Option<u64>,
        count: Option<u64>,
        now: std::time::Duration,
        limit: u64,
    ) -> Result<super::diagnostics::Archive, String> {
        let time = u64::try_from(now.as_nanos()).map_err(|_| "telemetry timestamp overflow")?;
        let hash = hex(&Sha256::digest(body));
        let partial = source == "partial-panic";
        let mut legacy_cbor = false;
        let (chunks, rendered, gaps) = if partial {
            let (rendered, gaps) =
                super::diagnostic_text::render(source, body, status.observed_at, &status.images)?;
            (vec![body], rendered, gaps)
        } else {
            let mut d = fval::wire::Decoder::new(body);
            let mut fval_chunks = Vec::new();
            let mut fval_err = None;
            while d.position() < body.len() {
                let start = d.position();
                if let Err(e) = d.skip() {
                    fval_err = Some(e.to_string());
                    break;
                }
                fval_chunks.push(&body[start..d.position()]);
            }
            if let Some(err) = fval_err {
                if let Some(cb_chunks) = split_legacy_cbor(body) {
                    if count.is_some_and(|n| n != cb_chunks.len() as u64) {
                        return Err("telemetry batch count mismatch".into());
                    }
                    legacy_cbor = true;
                    let (rendered, gaps) = super::diagnostic_text::render_legacy_cbor(
                        source,
                        &cb_chunks,
                        status.observed_at,
                    )?;
                    (cb_chunks, rendered, gaps)
                } else {
                    return Err(err);
                }
            } else {
                if fval_chunks.is_empty() {
                    return Err("empty telemetry record".into());
                }
                if count.is_some_and(|n| n != fval_chunks.len() as u64) {
                    return Err("telemetry batch count mismatch".into());
                }
                let (rendered, gaps) =
                    super::diagnostic_text::render(source, body, status.observed_at, &status.images)?;
                (fval_chunks, rendered, gaps)
            }
        };
        if chunks.is_empty() {
            return Err("empty telemetry record".into());
        }
        let lines = rendered.lines().collect::<Vec<_>>();
        if lines.len() != chunks.len() {
            return Err("telemetry text/FVal record mismatch".into());
        }
        let mut fval_buf = fval::wire::Encoder::to_vec();
        let mut text = String::new();
        for (index, (raw, line)) in chunks.iter().zip(lines).enumerate() {
            let priority = if source.contains("panic")
                || (!legacy_cbor && super::diagnostics::is_panic_record(raw))
                || (legacy_cbor && is_legacy_cbor_panic(raw))
            {
                "high"
            } else {
                "normal"
            };
            let kind = if priority == "high" { "panic" } else { source };
            let record_id = format!("{time}-{index}-{}", &hash[..16]);
            let record = TextRecord::parse(line).map_err(|e| e.to_string())?;
            envelope(
                &mut fval_buf,
                status,
                kind,
                priority,
                &record_id,
                time,
                raw,
                partial || legacy_cbor,
                source,
                seq.map(|n| n + index as u64),
                &hash,
                &record.kind,
                &gaps,
            );
            text.push_str(&super::telemetry_text::render(&record,time,&status.identity.id()?,priority,&status.images,&gaps)?);
        }
        let fval_bytes = fval_buf.finish_vec();
        let dir = self
            .paths
            .status
            .join(status.identity.id()?)
            .join("diagnostics");
        private_dir(&self.paths.status.join(status.identity.id()?))?;
        private_dir(&dir)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(dir.join(".telemetry.lock"))
            .map_err(|e| e.to_string())?;
        if unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&lock), libc::LOCK_EX) } != 0 {
            return Err("cannot lock telemetry log".into());
        }
        let checkpoint_path = dir.join(".telemetry.fval");
        let mut st = state(&checkpoint_path)?;
        let mut rotated = None;
        // A checkpoint naming an archive is an interrupted pair rotation. Finish both renames.
        if !st.base.is_empty() && st.base != "telemetry" {
            for ext in ["fval", "txt"] {
                let target = dir.join(format!("{}.{}", st.base, ext));
                let active = dir.join(format!("telemetry.{ext}"));
                if !target.exists() {
                    fs::rename(&active, &target).map_err(|e| e.to_string())?;
                }
                recover(&target, if ext == "fval" { st.fval } else { st.text })?
                    .sync_all()
                    .map_err(|e| e.to_string())?;
            }
            rotated = Some((st.generation, st.base.clone()));
            st = State {
                base: "telemetry".into(),
                started: now.as_secs(),
                generation: st.generation + 1,
                ..State::default()
            };
            atomic(&checkpoint_path, &checkpoint(&st))?;
        }
        if st.base.is_empty() {
            archive_legacy_cbor_pair(&dir, now.as_secs())?;
            st.base = "telemetry".into();
            st.started = now.as_secs();
            atomic(&checkpoint_path, &checkpoint(&st))?;
        }
        recover(&dir.join("telemetry.fval"), st.fval)?
            .sync_all()
            .map_err(|e| e.to_string())?;
        recover(&dir.join("telemetry.txt"), st.text)?
            .sync_all()
            .map_err(|e| e.to_string())?;
        if st.fval > 0
            && (week(st.started) != week(now.as_secs())
                || st.fval + fval_bytes.len() as u64 > limit
                || st.text + text.len() as u64 > limit)
        {
            let date = dated(st.started)?;
            let base = unique_archive_base(&dir, &date[..10]);
            let old_generation = st.generation;
            st.base = base.clone();
            atomic(&checkpoint_path, &checkpoint(&st))?;
            for ext in ["fval", "txt"] {
                fs::rename(
                    dir.join(format!("telemetry.{ext}")),
                    dir.join(format!("{base}.{ext}")),
                )
                .map_err(|e| e.to_string())?;
            }
            fs::File::open(&dir)
                .and_then(|f| f.sync_all())
                .map_err(|e| e.to_string())?;
            rotated = Some((old_generation, base));
            st = State {
                base: "telemetry".into(),
                started: now.as_secs(),
                generation: old_generation + 1,
                ..State::default()
            };
            atomic(&checkpoint_path, &checkpoint(&st))?;
        }
        let mut fb = recover(&dir.join(format!("{}.fval", st.base)), st.fval)?;
        let mut tx = recover(&dir.join(format!("{}.txt", st.base)), st.text)?;
        let offset = st.fval;
        let text_offset = st.text;
        fb.write_all(&fval_bytes)
            .and_then(|_| fb.sync_all())
            .map_err(|e| e.to_string())?;
        tx.write_all(text.as_bytes())
            .and_then(|_| tx.sync_all())
            .map_err(|e| e.to_string())?;
        st.fval += fval_bytes.len() as u64;
        st.text += text.len() as u64;
        atomic(&checkpoint_path, &checkpoint(&st))?;
        Ok(super::diagnostics::Archive {
            segment: Some(st.generation),
            rotated,
            source: source.into(),
            path: format!("diagnostics/{}.fval", st.base),
            text_path: Some(format!("diagnostics/{}.txt", st.base)),
            schema_gaps: gaps,
            sha256: hash,
            size_bytes: body.len(),
            first_seq: seq,
            count,
            offset: Some(offset),
            length: Some(fval_bytes.len() as u64),
            text_offset: Some(text_offset),
            text_length: Some(text.len() as u64),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    fn sample() -> Status {
        Status {
            identity: super::super::tests::config().identity,
            observed_at: 1000000,
            attempted_at: 1000000,
            endpoint: "tcp://unused:1".into(),
            intended_digest: None,
            observed_generation: None,
            images: vec![],
            files: vec![],
            flash: serde_json::json!({}),
            conditions: vec![],
            error: None,
            diagnostics: Default::default(),
        }
    }
    #[test]
    fn pair_recovery_rotation_and_sleep_fields() {
        let root = tempfile::tempdir().unwrap();
        let inv = super::super::tests::inventory(root.path());
        let s = sample();
        let body = b"\xf4\x07\xf4\x0c\x01\x0d\x01\x19\x01\xff\xff";
        let first = inv
            .append_at(
                &s,
                "stats",
                body,
                None,
                None,
                Duration::from_secs(1000000),
                MAX_BYTES,
            )
            .unwrap();
        let dir = inv.paths.status.join(s.identity.id().unwrap());
        let cb = dir.join(&first.path);
        let tx = dir.join(first.text_path.as_ref().unwrap());
        fs::OpenOptions::new()
            .append(true)
            .open(&cb)
            .unwrap()
            .write_all(b"broken-tail")
            .unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&tx)
            .unwrap()
            .write_all(b"broken-tail")
            .unwrap();
        let second = inv
            .append_at(
                &s,
                "stats",
                body,
                None,
                None,
                Duration::from_secs(1000001),
                MAX_BYTES,
            )
            .unwrap();
        assert_eq!(first.path, second.path);
        assert_eq!(second.offset, first.length);
        let all = fs::read(&cb).unwrap();
        let mut d = fval::wire::Decoder::new(&all);
        let mut n = 0;
        while d.position() < all.len() {
            d.skip().unwrap();
            n += 1;
        }
        assert_eq!(n, 2);
        let text = fs::read_to_string(&tx).unwrap();
        assert_eq!(text.lines().filter(|l|l.contains(" sleep dev=")).count(),2);
        let line=text.lines().find(|l|l.contains(" sleep dev=")).unwrap();
        let power=TextRecord::parse(line.split_once(' ').unwrap().1).unwrap();
        assert_eq!(power.fields["sleep_attempts"],"1");assert_eq!(power.fields["soft_sleep"],"1");
        let size_rotated = inv
            .append_at(
                &s,
                "stats",
                body,
                None,
                None,
                Duration::from_secs(1000002),
                1,
            )
            .unwrap();
        assert_eq!(size_rotated.path, "diagnostics/telemetry.fval");
        assert_ne!(size_rotated.segment, second.segment);
        assert!(
            dir.join(format!(
                "diagnostics/{}.fval",
                size_rotated.rotated.as_ref().unwrap().1
            ))
            .exists()
        );
        let week_rotated = inv
            .append_at(
                &s,
                "stats",
                body,
                None,
                None,
                Duration::from_secs(1000002 + 604800),
                MAX_BYTES,
            )
            .unwrap();
        assert_ne!(week_rotated.segment, size_rotated.segment);
        assert!(
            fs::read_to_string(dir.join(week_rotated.text_path.unwrap()))
                .unwrap()
                .contains("sleep_entries")
        );
    }
    #[test]
    fn interrupted_pair_rotation_finishes_without_losing_the_old_segment() {
        let root = tempfile::tempdir().unwrap();
        let inv = super::super::tests::inventory(root.path());
        let sample = sample();
        let first = inv
            .append_at(
                &sample,
                "stats",
                b"\xf4\xff",
                None,
                None,
                Duration::from_secs(1000000),
                MAX_BYTES,
            )
            .unwrap();
        let dir = inv
            .paths
            .status
            .join(sample.identity.id().unwrap())
            .join("diagnostics");
        let mut pending = state(&dir.join(".telemetry.fval")).unwrap();
        pending.base = "telemetry-1970-01-12".into();
        atomic(&dir.join(".telemetry.fval"), &checkpoint(&pending)).unwrap();
        fs::rename(
            dir.join("telemetry.fval"),
            dir.join("telemetry-1970-01-12.fval"),
        )
        .unwrap();
        let next = inv
            .append_at(
                &sample,
                "stats",
                b"\xf4\xff",
                None,
                None,
                Duration::from_secs(1000001),
                MAX_BYTES,
            )
            .unwrap();
        assert_eq!(
            next.rotated,
            Some((first.segment.unwrap(), "telemetry-1970-01-12".into()))
        );
        assert_eq!(
            fs::metadata(dir.join("telemetry-1970-01-12.fval"))
                .unwrap()
                .len(),
            first.length.unwrap()
        );
        assert_eq!(
            fs::metadata(dir.join("telemetry-1970-01-12.txt"))
                .unwrap()
                .len(),
            first.text_length.unwrap()
        );
        assert_eq!(next.path, "diagnostics/telemetry.fval");
        assert_eq!(next.offset, Some(0));
        assert_eq!(
            state(&dir.join(".telemetry.fval")).unwrap().base,
            "telemetry"
        );
    }
    #[test]
    fn failed_checkpoint_does_not_return_receipt() {
        let root = tempfile::tempdir().unwrap();
        let inv = super::super::tests::inventory(root.path());
        let s = sample();
        let path = inv
            .paths
            .status
            .join(s.identity.id().unwrap())
            .join("diagnostics");
        fs::create_dir_all(&path).unwrap();
        fs::create_dir(path.join(".telemetry.fval")).unwrap();
        assert!(
            inv.append_at(
                &s,
                "stats",
                b"\xf4\xff",
                None,
                None,
                Duration::from_secs(1000000),
                MAX_BYTES
            )
            .is_err()
        );
    }
    #[test]
    fn legacy_cbor_telemetry_files_rotate_cleanly_at_fval_switch() {
        let root = tempfile::tempdir().unwrap();
        let inv = super::super::tests::inventory(root.path());
        let s = sample();
        let dir = inv
            .paths
            .status
            .join(s.identity.id().unwrap())
            .join("diagnostics");
        fs::create_dir_all(&dir).unwrap();
        let legacy_cbor = b"\xa1a\x01";
        let legacy_txt = "1970-01-01T00:00:00.000Z legacy dev=x\n";
        fs::write(dir.join(".telemetry.cbor"), b"\xa1\x01\x69telemetry").unwrap();
        fs::write(dir.join("telemetry.cbor"), legacy_cbor).unwrap();
        fs::write(dir.join("telemetry.txt"), legacy_txt).unwrap();
        let archive = inv
            .append_at(
                &s,
                "stats",
                b"\xf4\xff",
                None,
                None,
                Duration::from_secs(1000000),
                MAX_BYTES,
            )
            .unwrap();
        assert_eq!(archive.path, "diagnostics/telemetry.fval");
        assert_eq!(archive.offset, Some(0));
        assert!(!dir.join(".telemetry.cbor").exists());
        assert!(!dir.join("telemetry.cbor").exists());
        let archived_cbor: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .filter(|n| n.starts_with("telemetry-") && n.ends_with(".cbor"))
            .collect();
        assert_eq!(archived_cbor.len(), 1);
        let stem = archived_cbor[0].strip_suffix(".cbor").unwrap();
        assert_eq!(fs::read(dir.join(&archived_cbor[0])).unwrap(), legacy_cbor);
        assert_eq!(fs::read_to_string(dir.join(format!("{stem}.txt"))).unwrap(), legacy_txt);
        let active_txt = fs::read_to_string(dir.join("telemetry.txt")).unwrap();
        assert!(!active_txt.contains("legacy dev=x"));
    }
}
