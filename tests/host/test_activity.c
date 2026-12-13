/* Activity classification runs after decoding, independently of the bearer. */
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include "xip_envelope.h"

int main(void)
{
    const uint8_t directed[] = {0xf4, 1, 46, 2, 1, 5, 0xf4, 0xff, 0xff};
    const uint8_t answer[] = {0xf4, 1, 46, 2, 1, 6, 0xf4, 0xff, 0xff};
    const uint8_t truncated[] = {0xf4, 1, 46, 2, 1, 5, 0xf4, 1};
    const uint8_t trailing[] = {0xf4, 1, 46, 2, 1, 5, 0xf4, 0xff, 0xff, 0};
    const uint8_t invalid_fields[] = {0xf4, 1, 46, 2, 1, 5, 0x01, 0xff};
    const uint8_t invalid_answer[] = {0xf4, 1, 46, 2, 1, 6, 0xf4, 0xff};
    assert(xip_envelope_activity(directed,sizeof directed,true));
    assert(xip_envelope_activity(answer,sizeof answer,true));
    assert(!xip_envelope_activity(directed,sizeof directed,false));
    assert(!xip_envelope_activity(answer,sizeof answer,false));
    assert(!xip_envelope_activity(truncated,sizeof truncated,true));
    assert(!xip_envelope_activity(trailing,sizeof trailing,true));
    assert(!xip_envelope_activity(invalid_fields,sizeof invalid_fields,true));
    assert(!xip_envelope_activity(invalid_answer,sizeof invalid_answer,true));
    puts("activity CBOR admission: ok");
    return 0;
}
