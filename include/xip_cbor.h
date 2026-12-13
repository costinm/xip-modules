/* SPDX-License-Identifier: Apache-2.0 */
/* Unified freestanding FVal2 codec wrapper for C runtime, loader, and C modules. */
#pragma once

#include <stddef.h>
#include <stdint.h>

#include "framed.h"

#ifdef __cplusplus
extern "C" {
#endif

#define XIP_CBOR_UINT   0
#define XIP_CBOR_NEGINT 1
#define XIP_CBOR_BYTES  2
#define XIP_CBOR_TEXT   2   /* Unified bytes/text primitive in FVal */
#define XIP_CBOR_ARRAY  4
#define XIP_CBOR_MAP    5
#define XIP_CBOR_BOOL   6   /* `arg` is 0 or 1 */
#define XIP_CBOR_NULL   7   /* NONE */

/* =========================================================================
 * FVal2 (`fval::wire`) backend via `include/framed.h`
 * ========================================================================= */

#define XIP_CBOR_EMPTY_MAP_BYTES { FVAL_OP_TAGGED, FVAL_OP_BREAK }
#define XIP_CBOR_EMPTY_MAP_LEN   2u

typedef struct {
    fval_w fw;
    uint16_t rem[16];
    uint8_t depth;
} xip_cbor_w;

static inline void xip_cbor_init(xip_cbor_w *w, uint8_t *buf, size_t cap)
{
    fval_init(&w->fw, buf, cap);
    w->depth = 0;
}

static inline void xip_cbor_step(xip_cbor_w *w)
{
    while (w->depth > 0 && w->rem[w->depth - 1] > 0) {
        w->rem[w->depth - 1]--;
        if (w->rem[w->depth - 1] == 0) {
            fval_end(&w->fw);
            w->depth--;
        } else {
            break;
        }
    }
}

static inline void xip_cbor_open_container(xip_cbor_w *w, uint8_t op, size_t count)
{
    fval_put1(&w->fw, op);
    if (count == 0) {
        fval_end(&w->fw);
        xip_cbor_step(w);
        return;
    }
    if (w->depth >= 16u || count > 0xFFFFu) {
        w->fw.overflow = 1;
        return;
    }
    w->rem[w->depth++] = (uint16_t)count;
}

static inline void xip_cbor_uint(xip_cbor_w *w, uint64_t v)  { fval_uint(&w->fw, v); xip_cbor_step(w); }
static inline void xip_cbor_int(xip_cbor_w *w, int64_t v)    { fval_int(&w->fw, v);  xip_cbor_step(w); }
static inline void xip_cbor_bytes(xip_cbor_w *w, const void *data, size_t n) { fval_bytes(&w->fw, data, n); xip_cbor_step(w); }
static inline void xip_cbor_text(xip_cbor_w *w, const char *s, size_t n)     { fval_bytes(&w->fw, s, n);    xip_cbor_step(w); }
static inline void xip_cbor_bool(xip_cbor_w *w, int v)       { fval_bool(&w->fw, v); xip_cbor_step(w); }
static inline void xip_cbor_null(xip_cbor_w *w)              { fval_none(&w->fw);    xip_cbor_step(w); }
static inline void xip_cbor_array(xip_cbor_w *w, size_t items) { xip_cbor_open_container(w, FVAL_OP_LIST, items); }
static inline void xip_cbor_map(xip_cbor_w *w, size_t pairs) {
    if (pairs > 0x7FFFu) { w->fw.overflow = 1; return; }
    xip_cbor_open_container(w, FVAL_OP_MAP, pairs * 2u);
}
static inline void xip_cbor_tagged(xip_cbor_w *w, size_t pairs) {
    if (pairs > 0x7FFFu) { w->fw.overflow = 1; return; }
    xip_cbor_open_container(w, FVAL_OP_TAGGED, pairs * 2u);
}
static inline void xip_cbor_raw(xip_cbor_w *w, const void *data, size_t n) { fval_put(&w->fw, data, n); xip_cbor_step(w); }
static inline void xip_cbor_put(xip_cbor_w *w, const void *data, size_t n) { xip_cbor_raw(w, data, n); }

/* Open-ended TAGGED prefix for streaming envelope heads (`xip_envelope_head`). */
static inline void xip_cbor_open_tagged_raw(xip_cbor_w *w) { fval_begin_tagged(&w->fw); }
static inline void xip_cbor_close_raw(xip_cbor_w *w)       { fval_end(&w->fw); }

static inline int xip_cbor_w_overflow(const xip_cbor_w *w) { return w->fw.overflow; }
static inline void xip_cbor_w_tail(xip_cbor_w *w, uint8_t **ptr, size_t *rem)
{
    *ptr = w->fw.p + w->fw.len;
    *rem = (w->fw.overflow || w->fw.len > w->fw.cap) ? 0 : (w->fw.cap - w->fw.len);
}
static inline void xip_cbor_w_advance(xip_cbor_w *w, size_t n)
{
    if (w->fw.overflow || n > w->fw.cap - w->fw.len) { w->fw.overflow = 1; return; }
    w->fw.len += n;
    xip_cbor_step(w);
}

static inline int xip_cbor_done(const xip_cbor_w *w)
{
    if (w->depth != 0) return -8;
    return fval_done(&w->fw);
}

static inline int xip_cbor_done_open(const xip_cbor_w *w) { return fval_done(&w->fw); }

/* ---- decoder ---- */
typedef struct { const uint8_t *p; size_t len; } xip_cbor_r;

typedef struct {
    uint8_t type;           /* XIP_CBOR_* */
    uint64_t arg;           /* UINT: value. NEGINT: -1 - arg. BOOL: 0/1. */
    const uint8_t *data;    /* BYTES/TEXT: pointer into input */
    size_t n;               /* BYTES/TEXT: byte len. ARRAY: items. MAP: pairs. */
    xip_cbor_r sub;         /* ARRAY/MAP: sub-reader over children */
} xip_cbor_item;

static inline void xip_cbor_reader(xip_cbor_r *r, const uint8_t *data, size_t len) { r->p = data; r->len = len; }

static inline int xip_cbor_is_map_head(const uint8_t *data, size_t len)
{
    return data && len > 0 && (data[0] == FVAL_OP_MAP || data[0] == FVAL_OP_TAGGED);
}

static inline int xip_cbor_next(xip_cbor_r *r, xip_cbor_item *it)
{
    fval_r fr;
    fval_reader(&fr, r->p, r->len);
    fval_item fi;
    if (fval_next(&fr, &fi) != FVAL_OK) return -1;
    it->data = 0; it->n = 0; it->arg = 0; it->sub.p = 0; it->sub.len = 0;
    switch (fi.type) {
    case FVAL_UINT:   it->type = XIP_CBOR_UINT;   it->arg = fi.arg; r->p = fr.p; r->len = fr.len; return 0;
    case FVAL_NEG:    it->type = XIP_CBOR_NEGINT; it->arg = fi.arg; r->p = fr.p; r->len = fr.len; return 0;
    case FVAL_BYTES:  it->type = XIP_CBOR_BYTES;  it->data = fi.data; it->n = fi.n; r->p = fr.p; r->len = fr.len; return 0;
    case FVAL_BOOL:   it->type = XIP_CBOR_BOOL;   it->arg = fi.arg; r->p = fr.p; r->len = fr.len; return 0;
    case FVAL_NONE:   it->type = XIP_CBOR_NULL;   r->p = fr.p; r->len = fr.len; return 0;
    case FVAL_LIST:
    case FVAL_MAP:
    case FVAL_TAGGED: {
        const uint8_t *inner = fr.p;
        size_t count = 0;
        while (fr.len > 0 && fr.p[0] != FVAL_OP_BREAK) {
            if (fi.type == FVAL_TAGGED) {
                fval_item k;
                if (fval_next(&fr, &k) != FVAL_OK || k.type != FVAL_UINT || k.arg == 0 ||
                    k.arg > FVAL_MAX_TAG) return -1;
                if (fval_validate_value(&fr) != FVAL_OK) return -1;
                count++;
            } else if (fi.type == FVAL_MAP) {
                if (fval_validate_value(&fr) != FVAL_OK) return -1;
                if (fval_validate_value(&fr) != FVAL_OK) return -1;
                count++;
            } else {
                if (fval_validate_value(&fr) != FVAL_OK) return -1;
                count++;
            }
        }
        if (fr.len == 0 || fr.p[0] != FVAL_OP_BREAK) return -1;
        it->type = (fi.type == FVAL_LIST) ? XIP_CBOR_ARRAY : XIP_CBOR_MAP;
        it->n = count;
        it->sub.p = inner;
        it->sub.len = (size_t)(fr.p - inner);
        fr.p++; fr.len--;
        r->p = fr.p; r->len = fr.len;
        return 0;
    }
    default:
        return -1;
    }
}

static inline int xip_cbor_skip(xip_cbor_r *r)
{
    fval_r fr;
    fval_reader(&fr, r->p, r->len);
    if (fval_validate_value(&fr) != FVAL_OK) return -1;
    r->p = fr.p; r->len = fr.len;
    return 0;
}

static inline int xip_cbor_valid_map(const uint8_t *data, size_t len)
{
    if (!xip_cbor_is_map_head(data, len)) return 0;
    fval_r fr;
    fval_reader(&fr, data, len);
    return fval_validate_value(&fr) == FVAL_OK && fr.len == 0;
}

static inline int xip_cbor_get(const uint8_t *data, size_t len, uint64_t key, xip_cbor_r *value)
{
    if (!xip_cbor_is_map_head(data, len)) return -1;
    fval_r fr;
    fval_reader(&fr, data, len);
    fval_item head;
    if (fval_next(&fr, &head) != FVAL_OK) return -1;
    while (fr.len > 0 && fr.p[0] != FVAL_OP_BREAK) {
        fval_item k;
        if (fval_next(&fr, &k) != FVAL_OK) return -1;
        if (head.type == FVAL_TAGGED) {
            if (k.type != FVAL_UINT || k.arg == 0 || k.arg > FVAL_MAX_TAG) return -1;
        } else {
            if (k.type != FVAL_UINT && k.type != FVAL_NEG && k.type != FVAL_BYTES && k.type != FVAL_BOOL) return -1;
        }
        if (k.type == FVAL_UINT && k.arg == key) {
            value->p = fr.p; value->len = fr.len;
            return 0;
        }
        if (fval_validate_value(&fr) != FVAL_OK) return -1;
    }
    if (fr.len == 0 || fr.p[0] != FVAL_OP_BREAK) return -1;
    return 1;
}

static inline int xip_cbor_sub_get(const xip_cbor_r *parent, uint64_t key, xip_cbor_r *value)
{
    return xip_cbor_get(parent->p, parent->len, key, value);
}

/* ---- shared convenience helpers ---- */

static inline int xip_cbor_as_int(const xip_cbor_item *it, int64_t *out)
{
    if (it->type == XIP_CBOR_UINT && it->arg <= 0x7fffffffffffffffull) { *out = (int64_t)it->arg; return 0; }
    if (it->type == XIP_CBOR_NEGINT && it->arg <= 0x7fffffffffffffffull) { *out = -1 - (int64_t)it->arg; return 0; }
    return -1;
}

static inline int xip_cbor_get_int(const uint8_t *data, size_t len, uint64_t key, int64_t *out)
{
    xip_cbor_r v; xip_cbor_item it;
    int rc = xip_cbor_get(data, len, key, &v);
    if (rc) return rc;
    return xip_cbor_next(&v, &it) || xip_cbor_as_int(&it, out) ? -1 : 0;
}

static inline int xip_cbor_sub_get_int(const xip_cbor_r *parent, uint64_t key, int64_t *out)
{
    xip_cbor_r v; xip_cbor_item it;
    int rc = xip_cbor_sub_get(parent, key, &v);
    if (rc) return rc;
    return xip_cbor_next(&v, &it) || xip_cbor_as_int(&it, out) ? -1 : 0;
}

static inline int xip_cbor_get_str(const uint8_t *data, size_t len, uint64_t key, uint8_t type, const uint8_t **s, size_t *n)
{
    xip_cbor_r v; xip_cbor_item it;
    int rc = xip_cbor_get(data, len, key, &v);
    if (rc) return rc;
    if (xip_cbor_next(&v, &it) || it.type != type) return -1;
    *s = it.data; *n = it.n;
    return 0;
}

#ifdef __cplusplus
}
#endif
