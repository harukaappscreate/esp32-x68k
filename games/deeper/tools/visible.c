/* DEEPER - for every step of the camera: which polygons can be seen at all,
 * and in which order they have to be drawn (far to near, as few mistakes as
 * possible). Runs on the development machine.
 * Copyright (c) 2026 haruka_apps. MIT License.
 *
 * stdin:  polygons, steps; per polygon: flags (1 lies on another one, 2
 *         stands on another one), smallest size in dots, the first and the
 *         last step where it exists, number of points, points (x y z); per step: camera x y z, 9 numbers
 *         of the rotation (rows: right, down, ahead).
 * stdout: per step: count, polygon numbers. */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define W 256
#define H 256
#define FOCUS 200.0
#define NEAR 64.0
#define MAXP 2048

struct poly { int decal, min, from, to, n; double p[12][3]; double nrm[3], d; };
static struct poly P[MAXP];
static float zbuf[H][W];
static short top[H][W];
static int seen[MAXP];
static double cost[MAXP]; /* cycles of the 68000, estimated */
static double worth[MAXP];
static double far = 1e9;  /* nothing beyond this distance */
static int drawn[MAXP];   /* the step after the last one that shows it */
static unsigned (*before)[MAXP]; /* before[a][b]: dots where a must be drawn before b */

typedef void (*dot)(int id, int x, int y, float iz);

static void put_z(int id, int x, int y, float iz) {
    if (P[id].decal & 1) iz *= 1.015f;
    if (iz > zbuf[y][x]) { zbuf[y][x] = iz; top[y][x] = (short)id; }
}
static void put_order(int id, int x, int y, float iz) {
    int t = top[y][x];
    (void)iz;
    if (t != id && t >= 0) before[id][t]++;
}

/* Rasterise polygon id seen from camera c with rotation m. */
static void raster(int id, const double *c, const double *m, dot f) {
    const struct poly *q = &P[id];
    double v[13][3], w[26][3], s[26][2], nx, ny, nz, d, a, b, e;
    int i, k = 0, y0, y1;
    d = q->nrm[0] * c[0] + q->nrm[1] * c[1] + q->nrm[2] * c[2] - q->d;
    if (d <= 0.5) return;
    for (i = 0; i < q->n; i++) {
        double r[3] = {q->p[i][0] - c[0], q->p[i][1] - c[1], q->p[i][2] - c[2]};
        for (int j = 0; j < 3; j++) v[i][j] = m[j * 3] * r[0] + m[j * 3 + 1] * r[1] + m[j * 3 + 2] * r[2];
    }
    for (i = 0; i < q->n; i++) {
        double *p = v[i], *r = v[(i + 1) % q->n];
        if (p[2] >= NEAR) memcpy(w[k++], p, sizeof w[0]);
        if ((p[2] >= NEAR) != (r[2] >= NEAR)) {
            double t = (NEAR - p[2]) / (r[2] - p[2]);
            for (int j = 0; j < 3; j++) w[k][j] = p[j] + (r[j] - p[j]) * t;
            k++;
        }
    }
    if (k < 3) return;
    /* 1/z over the screen from the plane of the polygon. */
    nx = m[0] * q->nrm[0] + m[1] * q->nrm[1] + m[2] * q->nrm[2];
    ny = m[3] * q->nrm[0] + m[4] * q->nrm[1] + m[5] * q->nrm[2];
    nz = m[6] * q->nrm[0] + m[7] * q->nrm[1] + m[8] * q->nrm[2];
    a = -nx / FOCUS / d; b = -ny / FOCUS / d; e = -nz / d;
    for (i = 0; i < q->n && v[i][2] > far; i++) {}
    if (i == q->n) return;
    double lo = 1e9, hi = -1e9;
    for (i = 0; i < k; i++) {
        s[i][0] = 128 + FOCUS * w[i][0] / w[i][2];
        s[i][1] = 128 + FOCUS * w[i][1] / w[i][2];
        if (s[i][1] < lo) lo = s[i][1];
        if (s[i][1] > hi) hi = s[i][1];
    }
    cost[id] = 1600 + 700 * q->n;
    y0 = lo < 0 ? 0 : (int)ceil(lo - 0.5);
    y1 = hi > H ? H : (int)ceil(hi - 0.5);
    for (int y = y0; y < y1; y++) {
        double yy = y + 0.5, l = 1e9, r = -1e9;
        for (i = 0; i < k; i++) {
            double *p = s[i], *t = s[(i + 1) % k];
            if ((p[1] <= yy) == (t[1] <= yy)) continue;
            double x = p[0] + (t[0] - p[0]) * (yy - p[1]) / (t[1] - p[1]);
            if (x < l) l = x;
            if (x > r) r = x;
        }
        cost[id] += 146;
        int x0 = l < 0 ? 0 : (int)ceil(l - 0.5), x1 = r > W ? W : (int)ceil(r - 0.5);
        if (x1 > x0) cost[id] += x1 - x0 < 48 ? 6 * (x1 - x0) : 60 + 4.5 * (x1 - x0);
        for (int x = x0; x < x1; x++) f(id, x, y, (float)(a * (x + 0.5 - 128) + b * (yy - 128) + e));
    }
}

int main(int argc, char **argv) {
    int np, ns, budget = argc > 1 ? atoi(argv[1]) * 1000 : 1 << 30, over = 0;
    if (argc > 2 && atoi(argv[2]) > 0) far = atoi(argv[2]);
    double sum = 0, most = 0, wrong = 0, dots = 0, need = 0, hardest = 0;
    int hard_step = 0;
    if (scanf("%d %d", &np, &ns) != 2 || np > MAXP) return 1;
    before = calloc(MAXP, sizeof *before);
    for (int i = 0; i < np; i++) {
        struct poly *q = &P[i];
        double l;
        if (scanf("%d %d %d %d %d", &q->decal, &q->min, &q->from, &q->to, &q->n) != 5) return 1;
        for (int j = 0; j < q->n; j++)
            if (scanf("%lf %lf %lf", &q->p[j][0], &q->p[j][1], &q->p[j][2]) != 3) return 1;
        for (int j = 0; j < q->n; j++) {
            double *a = q->p[j], *b = q->p[(j + 1) % q->n];
            q->nrm[0] += (a[1] - b[1]) * (a[2] + b[2]);
            q->nrm[1] += (a[2] - b[2]) * (a[0] + b[0]);
            q->nrm[2] += (a[0] - b[0]) * (a[1] + b[1]);
        }
        l = sqrt(q->nrm[0] * q->nrm[0] + q->nrm[1] * q->nrm[1] + q->nrm[2] * q->nrm[2]);
        for (int j = 0; j < 3; j++) q->nrm[j] /= l;
        for (int j = 0; j < q->n; j++)
            q->d += (q->nrm[0] * q->p[j][0] + q->nrm[1] * q->p[j][1] + q->nrm[2] * q->p[j][2]) / q->n;
    }
    for (int s = 0; s < ns; s++) {
        double c[3], m[9];
        int list[MAXP], n = 0, out[MAXP];
        for (int i = 0; i < 3; i++) if (scanf("%lf", &c[i]) != 1) return 1;
        for (int i = 0; i < 9; i++) if (scanf("%lf", &m[i]) != 1) return 1;
        memset(zbuf, 0, sizeof zbuf);
        memset(top, -1, sizeof top);
        memset(seen, 0, sizeof seen);
        memset(cost, 0, sizeof cost);
        for (int i = 0; i < np; i++) if (s >= P[i].from && s <= P[i].to) raster(i, c, m, put_z);
        for (int y = 0; y < H; y++) for (int x = 0; x < W; x++) if (top[y][x] >= 0) seen[top[y][x]]++;
        for (int i = 0; i < np; i++) if (seen[i] >= (drawn[i] == s ? P[i].min * 2 / 3 : P[i].min)) list[n++] = i;
        /* What was drawn in the step before stays more easily: no flicker. */
        for (int i = 0; i < n; i++) worth[list[i]] = seen[list[i]] * (drawn[list[i]] == s ? 6 : 1) / cost[list[i]];
        /* Too much work: leave out what shows least for its work. */
        double work = 0;
        for (int i = 0; i < n; i++) work += cost[list[i]];
        while (work > budget) {
            int k = -1;
            for (int i = 0; i < n; i++) if (P[list[i]].decal && (k < 0 || worth[list[i]] < worth[list[k]])) k = i;
            if (k < 0) break;
            work -= cost[list[k]];
            list[k] = list[--n];
        }
        for (int i = 0; i < n; i++) drawn[list[i]] = s + 1;
        over += work > budget;
        if (work > hardest) { hardest = work; hard_step = s; }
        for (int i = 0; i < n; i++) for (int j = 0; j < n; j++) before[list[i]][list[j]] = 0;
        /* What is on top now, without the polygons left out. */
        memset(zbuf, 0, sizeof zbuf);
        memset(top, -1, sizeof top);
        for (int i = 0; i < n; i++) raster(list[i], c, m, put_z);
        for (int i = 0; i < n; i++) raster(list[i], c, m, put_order);
        for (int y = 0; y < H; y++) for (int x = 0; x < W; x++) if (top[y][x] >= 0) need++;
        for (int i = 0; i < n; i++) for (int j = 0; j < n; j++) dots += before[list[i]][list[j]];
        printf("%d", n);
        int left = n, k = 0;
        while (left) {
            int best = -1;
            unsigned cost = ~0u;
            for (int i = 0; i < left; i++) {
                unsigned w = 0;
                for (int j = 0; j < left; j++) w += before[list[j]][list[i]];
                if (w < cost) { cost = w; best = i; }
            }
            wrong += cost;
            out[k++] = list[best];
            memmove(list + best, list + best + 1, (--left - best) * sizeof *list);
        }
        for (int i = 0; i < n; i++) printf(" %d", out[i]);
        printf("\n");
        sum += n;
        if (n > most) most = n;
    }
    fprintf(stderr, "visible: %.1f polygons per step, at most %.0f; dots: %.0f drawn for %.0f, %.0f wrong\n", sum / ns, most,
            (dots + need) / ns, need / ns, wrong / ns);
    fprintf(stderr, "work: at most %.0f thousand cycles (step %d), %d steps over the budget\n", hardest / 1000, hard_step, over);
    return 0;
}
