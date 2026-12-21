/* Minimal runtime for the MC68000 (no libc).
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "x68k.h"

void *memset(void *d, int c, unsigned long n) {
    u8 *p = d;
    while (n--) *p++ = (u8)c;
    return d;
}

void *memcpy(void *d, const void *s, unsigned long n) {
    u8 *p = d;
    const u8 *q = s;
    while (n--) *p++ = *q++;
    return d;
}

void *memmove(void *d, const void *s, unsigned long n) {
    u8 *p = d;
    const u8 *q = s;
    if (p < q) {
        while (n--) *p++ = *q++;
    } else {
        p += n;
        q += n;
        while (n--) *--p = *--q;
    }
    return d;
}

/* Shift-and-subtract division (slow; not used in the frame loop). */
unsigned long __udivsi3(unsigned long n, unsigned long d) {
    unsigned long q = 0, r = 0;
    int i;
    for (i = 31; i >= 0; i--) {
        r = (r << 1) | ((n >> i) & 1);
        if (r >= d) {
            r -= d;
            q |= 1UL << i;
        }
    }
    return q;
}

unsigned long __umodsi3(unsigned long n, unsigned long d) {
    unsigned long r = 0;
    int i;
    for (i = 31; i >= 0; i--) {
        r = (r << 1) | ((n >> i) & 1);
        if (r >= d) r -= d;
    }
    return r;
}

long __divsi3(long n, long d) {
    int neg = 0;
    unsigned long q;
    if (n < 0) { n = -n; neg ^= 1; }
    if (d < 0) { d = -d; neg ^= 1; }
    q = __udivsi3((unsigned long)n, (unsigned long)d);
    return neg ? -(long)q : (long)q;
}

long __modsi3(long n, long d) {
    int neg = n < 0;
    unsigned long r;
    if (n < 0) n = -n;
    if (d < 0) d = -d;
    r = __umodsi3((unsigned long)n, (unsigned long)d);
    return neg ? -(long)r : (long)r;
}
