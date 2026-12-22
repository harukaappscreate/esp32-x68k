/* DEEPER - cutting polygons at the near plane and at the edges of the screen.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"

#define NEAR 256

static s16 *put(s16 *o, const s16 *v) {
    s16 q = view_reciprocal[(u16)v[2] >> 1];
    s32 x = ((muls16(v[0], q) * 2) >> 16) + 128, y = ((muls16(v[1], q) * 2) >> 16) + 128;
    o[0] = (s16)x;
    o[1] = (s16)y;
    return o + 2;
}

/* a + (b - a) * n / d with 0 <= n <= d */
static s16 part(s16 a, s16 b, s16 n, s16 d) {
    s32 r;
    /* The difference may need 17 bits: halve it. */
    s16 h = (s16)(((s32)b - a) >> 1);
    s16 q;
    r = muls16(h, n);
    __asm__("divs.w %1,%0" : "+d"(r) : "d"(d) : "cc");
    q = (s16)r;
    return (s16)(a + q + q);
}

/* A point in front of the camera, before the projection. */
static void in_space(const struct view *v, const struct point *p, s16 *o) {
    const struct coordinate *x = (const struct coordinate *)((const u8 *)v->coordinates + p->at[0]),
                            *y = (const struct coordinate *)((const u8 *)v->coordinates + p->at[1]),
                            *z = (const struct coordinate *)((const u8 *)v->coordinates + p->at[2]);
    o[0] = x->turned[0] + y->turned[0] + z->turned[0];
    o[1] = x->turned[1] + y->turned[1] + z->turned[1];
    o[2] = p->z;
}

/* A polygon that lies partly outside. pts: number of points - 1, x, y, ...
 * as collect() left them; gets the points that remain, and the first one
 * again. Returns their number (0: nothing left). */
int clip(const struct view *v, const u16 *polygon, s16 *pts) {
    static s16 buf[2][20 * 2];
    s16 *s = buf[0], *o;
    int n = polygon[0] + 1, i, side;
    u16 any = 0;

    for (i = 0; i < n; i++) any |= ((const struct point *)((const u8 *)v->points + polygon[4 + i]))->code;
    if (any & 16) {
        /* At the near plane, in space. */
        static s16 w[12][3];
        const s16 *a, *b;
        for (i = 0; i < n; i++) in_space(v, (const struct point *)((const u8 *)v->points + polygon[4 + i]), w[i]);
        o = s;
        a = w[n - 1];
        for (i = 0; i < n; i++, a = b) {
            b = w[i];
            if ((a[2] < NEAR) != (b[2] < NEAR)) {
                s16 m[3];
                const s16 *f = a[2] < NEAR ? a : b, *g = a[2] < NEAR ? b : a;
                s16 d = (s16)(((s32)g[2] - f[2]) >> 1), k = (s16)(((s32)NEAR - f[2]) >> 1);
                if (d < 1) d = 1;
                m[0] = part(f[0], g[0], k, d);
                m[1] = part(f[1], g[1], k, d);
                m[2] = NEAR;
                o = put(o, m);
            }
            if (b[2] >= NEAR) o = put(o, b);
        }
        n = (int)(o - s) / 2;
        if (n < 3) return 0;
        any = 0;
        for (i = 0; i < n; i++) {
            if (s[i * 2] < 0) any |= 1;
            if (s[i * 2] > 256) any |= 2;
            if (s[i * 2 + 1] < 0) any |= 4;
            if (s[i * 2 + 1] > 256) any |= 8;
        }
    } else {
        for (i = 0; i < n * 2; i++) s[i] = pts[i + 1];
    }

    for (side = 0; side < 4; side++) {
        const s16 *a, *b;
        s16 lim = side & 1 ? 256 : 0;
        int ax = side >> 1, m = 0;
        if (!(any & (1 << side))) continue;
        o = s == buf[0] ? buf[1] : buf[0];
        a = s + (n - 1) * 2;
        for (i = 0; i < n; i++, a = b) {
            s16 da, db;
            b = s + i * 2;
            da = side & 1 ? lim - a[ax] : a[ax];
            db = side & 1 ? lim - b[ax] : b[ax];
            if ((da < 0) != (db < 0)) {
                /* From the outer point in, so that neighbours agree. */
                const s16 *f = da < 0 ? a : b, *g = da < 0 ? b : a;
                s16 k = da < 0 ? -da : -db;
                s32 d = (s32)k + (da < 0 ? db : da);
                if (d > 32767) { d >>= 1; k >>= 1; }
                o[m * 2 + ax] = lim;
                o[m * 2 + 1 - ax] = part(f[1 - ax], g[1 - ax], k, (s16)d);
                m++;
            }
            if (db >= 0) {
                o[m * 2] = b[0];
                o[m * 2 + 1] = b[1];
                m++;
            }
        }
        n = m;
        s = o;
        if (n < 3) return 0;
    }
    pts[0] = n - 1;
    for (i = 0; i < n * 2; i++) pts[i + 1] = s[i];
    pts[n * 2 + 1] = s[0];
    pts[n * 2 + 2] = s[1];
    return n;
}

/* Tables for a small set of points: every coordinate that occurs is there
 * once. */
void view_points(struct view *v, const s16 (*from)[3], u16 n) {
    u16 i, k, used = 0;
    for (i = 0; i < n; i++) {
        struct point *p = &v->points[i];
        p->stamp = 0;
        for (k = 0; k < 3; k++) {
            u16 j;
            s16 value = from[i][k] * 8;
            for (j = 0; j < used; j++)
                if (v->coordinates[j].value == value && (v->coordinates[j].stamp >> 8) == k) break;
            if (j == used) {
                v->coordinates[j].value = value;
                v->coordinates[j].stamp = k << 8;
                used++;
            }
            p->at[k] = j * sizeof(struct coordinate);
        }
    }
    for (i = 0; i < used; i++) v->coordinates[i].stamp = 0;
}
