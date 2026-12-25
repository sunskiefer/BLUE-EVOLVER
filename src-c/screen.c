/* BLUE-EVOLVER: the pages onto the Force's / MPC's screen, and the touchscreen. The display code is L'Cronx's MPC Screen Overlay
 * Framework (sunskiefer/MPC-os-screen-overlay-drawing-and-usage), as in SAMPLELIB and WEBSHRUB: a spare display layer over the plugin page
 * (MPC OS 3.9.1 on the Force), or painted into MPC's own picture (newer MPC OS, Gen2). 
 * One thread serves every BLUE-EVOLVER track: the page on the display says which page and which instance it is (skin markers). */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <poll.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>
#include <drm/drm.h>
#include <drm/drm_mode.h>
#include <drm/drm_fourcc.h>
#include <linux/input.h>
#include "blue.h"
#include "frame_hook.h"
#include "marks.h"

typedef struct { uint32_t handle, pitch, fb_id; uint64_t size; uint8_t *map; } ovl_buf_t;
typedef struct {
    int fd, crtc_index, bufd;
    uint32_t crtc_id, plane_id, format, disp_w, disp_h, primary;
    uint64_t zpos_max;
    int has_zpos;
    ovl_buf_t buf[2];
    int fb_logged, fb_err_logged, fmt_unknown, no_vblank, frame_mode;
    int have_page, rot, lw, lh, box_x, box_y, pl_x, pl_y, pw, ph;
    unsigned fb_w, fb_h, geom;
    volatile int page; int id;   /* what the markers say; page -1: not on screen */
    int clip;              /* layer mode: MPC shows something of its own over the page from this column on (its Q-Link panel) */
    uint32_t *fpx;
    uint32_t cur_fb; long flips;   /* MPC's picture on the display, and how often it changed */
    int no_frame;
} overlay_t;

static void logf_(overlay_t *o, const char *fmt, ...) {
    char t[600]; va_list ap; (void)o;
    va_start(ap, fmt); vsnprintf(t, sizeof t, fmt, ap); va_end(ap);
    ss_log("screen: %s", t);
}
#include "drm.inc"

/* ================================================================ where the page is */
static inline void ui_to_fb(int rot, int lw, int lh, int u, int v, int *x, int *y) {
    switch (rot) {
    case 0: *x = u; *y = v; break;
    case 1: *x = lh - 1 - v; *y = u; break;
    case 2: *x = lw - 1 - u; *y = lh - 1 - v; break;
    default: *x = v; *y = lw - 1 - u; break;
    }
}
static inline void fb_to_ui_f(int rot, int lw, int lh, float x, float y, float *u, float *v) {
    switch (rot) {
    case 0: *u = x; *v = y; break;
    case 1: *u = y; *v = (float)lh - x; break;
    case 2: *u = (float)lw - x; *v = (float)lh - y; break;
    default: *u = (float)lw - y; *v = x; break;
    }
}
static int rd(const fbmap_t *m, int rot, int lw, int lh, int u, int v, uint8_t *c) { int x, y; ui_to_fb(rot, lw, lh, u, v, &x, &y); return px_rgb(m, x, y, c); }
/* a marker: three fixed colours and a fourth that carries the page's number. -1: not there */
static int marker(const fbmap_t *m, int rot, int lw, int lh, int u, int v, const uint8_t mk[3][3]) {
    uint8_t c[3];
    for (int k = 0; k < 3; k++) if (!rd(m, rot, lw, lh, u + (k & 1), v + (k >> 1), c) || !near_(c, mk[k])) return -1;
    if (!rd(m, rot, lw, lh, u + 1, v + 1, c) || abs(c[1] - PAGE_MARK_G) > 8 || abs(c[2] - PAGE_MARK_B) > 8) return -1;
    int p = (c[0] - PAGE_MARK_R0 + PAGE_MARK_STEP / 2) / PAGE_MARK_STEP;
    return p >= 0 && p < NPAGES && abs(c[0] - PAGE_MARK_R0 - p * PAGE_MARK_STEP) <= 5 ? p : -1;
}
static int page_known(const fbmap_t *m, const overlay_t *o) {
    int p = marker(m, o->rot, o->lw, o->lh, o->box_x, o->box_y, MARK_TL);
    return p >= 0 ? p : marker(m, o->rot, o->lw, o->lh, o->box_x + PAGE_W - 2, o->box_y + PAGE_H - 2, MARK_BR);
}
static int find_page(const fbmap_t *m, overlay_t *o) {
    for (int r = 0; r < 4; r++) {
        int LW = (r & 1) ? (int)m->h : (int)m->w, LH = (r & 1) ? (int)m->w : (int)m->h;
        if (LW < PAGE_W - 4 || LH < PAGE_H - 4) continue;
        for (int y0 = -2; y0 <= LH - PAGE_H + 2; y0++)
            for (int x0 = -2; x0 <= LW - PAGE_W + 2; x0++) {
                int p = marker(m, r, LW, LH, x0, y0, MARK_TL);
                if (p < 0 || marker(m, r, LW, LH, x0 + PAGE_W - 2, y0 + PAGE_H - 2, MARK_BR) != p) continue;
                int moved = !o->have_page || r != o->rot || LW != o->lw || x0 != o->box_x || y0 != o->box_y;
                o->rot = r; o->lw = LW; o->lh = LH; o->box_x = x0; o->box_y = y0;
                int xa, ya, xb, yb;
                ui_to_fb(r, LW, LH, x0, y0, &xa, &ya);
                ui_to_fb(r, LW, LH, x0 + PAGE_W - 1, y0 + PAGE_H - 1, &xb, &yb);
                o->pl_x = xa < xb ? xa : xb; o->pl_y = ya < yb ? ya : yb; o->pw = abs(xa - xb) + 1; o->ph = abs(ya - yb) + 1;
                if (o->pl_x < 0 || o->pl_y < 0 || o->pl_x + o->pw > (int)m->w || o->pl_y + o->ph > (int)m->h) { logf_(o, "the page does not fit on the display"); return -1; }
                if (moved) { o->geom++; logf_(o, "BLUE-EVOLVER's page found: display %ux%u, MPC's screen turned %s, page at %d,%d", m->w, m->h, r == 0 ? "not at all" : r == 1 ? "90 clockwise" : r == 2 ? "180" : "90 anticlockwise", x0, y0); }
                o->have_page = 1;
                return p;
            }
    }
    return -1;
}
static int is_key_(const uint8_t *c) { return fh_is_key((uint32_t)c[0] << 16 | (uint32_t)c[1] << 8 | c[2]); }
/* the page's ground, or a pixel of ours painted into it earlier */
static int bare(const fbmap_t *m, const overlay_t *o, int u, int v) {
    uint8_t c[3]; int x, y;
    ui_to_fb(o->rot, o->lw, o->lh, o->box_x + u, o->box_y + v, &x, &y);
    if (!px_rgb(m, x, y, c)) return -1;
    if (is_key_(c)) return 1;
    return (m->fmt == DRM_FORMAT_XRGB8888 || m->fmt == DRM_FORMAT_ARGB8888 || m->fmt == DRM_FORMAT_XBGR8888 || m->fmt == DRM_FORMAT_ABGR8888) && m->map[(size_t)y * m->pitch + (size_t)x * 4 + 3] == 0xFE;
}
/* the instance's number: a small dark patch MPC shows for the parameter "inst" */
static int read_id(const fbmap_t *m, const overlay_t *o) {
    uint8_t c[3];
    if (!rd(m, o->rot, o->lw, o->lh, o->box_x + ID_X + 4, o->box_y + ID_Y + 4, c) || abs(c[0] - ID_R) > 4 || abs(c[2] - ID_B) > 4) return -1;
    int i = (c[1] - ID_G0 + ID_STEP / 2) / ID_STEP;
    return i >= 0 && i < NIDS && abs(c[1] - ID_G0 - i * ID_STEP) <= 4 ? i : -1;
}
/* MPC's own panel over the right of the page (the Q-Links it shows while one is turned): from which column on. Read on three rows */
static int read_clip(const fbmap_t *m, const overlay_t *o) {
    static const int rows[3] = {3, 332, 620};
    int best[3];
    for (int r = 0; r < 3; r++) {
        int x = PAGE_W - 6;
        if (bare(m, o, x, rows[r]) < 0) return PAGE_W;
        while (x > 300 && !bare(m, o, x, rows[r])) x -= 4;
        best[r] = x >= PAGE_W - 6 ? PAGE_W : x + 4;
    }
    int lo = best[0] < best[1] ? best[0] : best[1], hi = best[0] < best[1] ? best[1] : best[0];
    int med = best[2] < lo ? lo : best[2] > hi ? hi : best[2];
    /* anything else MPC draws over the page (a pop-up of its own): everything there is MPC's until it is gone. The page itself is all key colour */
    for (int y = 40; y < PAGE_H; y += 91) for (int x = 24; x < med - 8; x += 88) if (!bare(m, o, x, y)) return 0;
    return med;
}
/* o->page is set once, at the end: MPC's own thread reads it (frame_check) while this looks */
static void locate(overlay_t *o, int full) {
    fbmap_t m;
    if (scanout_open(o, &m)) { o->page = -1; o->fmt_unknown = o->fb_err_logged > 0; return; }
    o->fmt_unknown = 0;
    o->fb_w = m.w; o->fb_h = m.h;
    if (m.fb_id != o->cur_fb) { o->cur_fb = m.fb_id; o->flips++; }
    int p = o->have_page ? page_known(&m, o) : -1;
    if (p < 0 && full) p = find_page(&m, o);
    if (p >= 0) { o->id = read_id(&m, o); o->clip = o->frame_mode ? PAGE_W : read_clip(&m, o); if (!o->clip) p = -1; }
    o->page = p;
    scanout_close(&m);
}

/* ================================================================ touch */
/* every touchscreen there is: the machine's own, and the one a remote screen server makes when a viewer connects (it comes and goes) */
#define NTD 6
typedef struct { int fd, mt, minx, maxx, miny, maxy, slot; dev_t rdev; char name[64]; struct { int down, was, x, y, id; float lx, ly; } s[10]; } touch_t;
#define TBIT(a, n) (((a)[(n) / 8] >> ((n) % 8)) & 1)
static int g_finger[10];   /* the fingers the pages know, over all touchscreens */
static int touch_try(overlay_t *o, touch_t *t, int n, const char *dev, int strict) {
    int fd = open(dev, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) return 0;
    struct stat st;
    memset(&st, 0, sizeof st);
    if (!fstat(fd, &st) && S_ISCHR(st.st_mode)) for (int k = 0; k < n; k++) if (t[k].fd >= 0 && t[k].rdev == st.st_rdev) { close(fd); return 0; }
    uint8_t props[(INPUT_PROP_MAX + 8) / 8 + 1], ab[(ABS_MAX + 8) / 8 + 1];
    char name[64] = "";
    memset(props, 0, sizeof props); memset(ab, 0, sizeof ab);
    ioctl(fd, EVIOCGNAME(sizeof name - 1), name);
    int direct = ioctl(fd, EVIOCGPROP(sizeof props), props) >= 0 && TBIT(props, INPUT_PROP_DIRECT);
    if (strict && !direct && !strstr(name, "ouch")) { close(fd); return 0; }
    ioctl(fd, EVIOCGBIT(EV_ABS, sizeof ab), ab);
    int mt = TBIT(ab, ABS_MT_POSITION_X) && TBIT(ab, ABS_MT_POSITION_Y) && TBIT(ab, ABS_MT_SLOT), sg = TBIT(ab, ABS_X) && TBIT(ab, ABS_Y);
    struct input_absinfo ax, ay;
    if ((!mt && !sg) || ioctl(fd, EVIOCGABS(mt ? ABS_MT_POSITION_X : ABS_X), &ax) || ioctl(fd, EVIOCGABS(mt ? ABS_MT_POSITION_Y : ABS_Y), &ay) ||
        ax.maximum <= ax.minimum || ay.maximum <= ay.minimum) { close(fd); return 0; }
    for (int k = 0; k < n; k++) if (t[k].fd < 0) {
        memset(&t[k], 0, sizeof t[k]);
        t[k].fd = fd; t[k].mt = mt; t[k].minx = ax.minimum; t[k].maxx = ax.maximum; t[k].miny = ay.minimum; t[k].maxy = ay.maximum; t[k].rdev = st.st_rdev;
        snprintf(t[k].name, sizeof t[k].name, "%s", name);
        logf_(o, "touch: %s \"%s\", x %d..%d, y %d..%d, multitouch %d", dev, name, t[k].minx, t[k].maxx, t[k].miny, t[k].maxy, mt);
        return 1;
    }
    close(fd);
    return 0;
}
static void touch_scan(overlay_t *o, touch_t *t) {
    int have = 0;
    for (int strict = 1; strict >= 0; strict--) {
        for (int i = -1; i < 32; i++) {
            char dev[64];
            if (i < 0) snprintf(dev, sizeof dev, "/dev/input/touchscreen0"); else snprintf(dev, sizeof dev, "/dev/input/event%d", i);
            touch_try(o, t, NTD, dev, strict);
        }
        for (int k = 0; k < NTD; k++) have += t[k].fd >= 0;
        if (have) return;   /* only when none calls itself a touchscreen: anything with a position */
    }
    logf_(o, "touch: no touchscreen found");
}
/* /dev/input changes when a device comes or goes: look then, and once more a second later (its access rights may come after it) */
static void touch_watch(overlay_t *o, touch_t *t, double now) {
    static double last; static struct timespec seen; static int again;
    if (now - last < 500) return;
    last = now;
    struct stat st;
    if (stat("/dev/input", &st)) return;
    if (st.st_mtim.tv_sec != seen.tv_sec || st.st_mtim.tv_nsec != seen.tv_nsec) { seen = st.st_mtim; again = 3; }
    if (again > 0) { again--; touch_scan(o, t); }
}
static void touch_sync(overlay_t *o, touch_t *t, int shown) {
    float fw = (float)(o->fb_w ? o->fb_w : o->disp_w), fh = (float)(o->fb_h ? o->fb_h : o->disp_h);
    for (int i = 0; i < 10; i++) {
        if (!t->s[i].down && !t->s[i].was) continue;
        float u, v, dx = (float)(t->s[i].x - t->minx) / (float)(t->maxx - t->minx) * fw, dy = (float)(t->s[i].y - t->miny) / (float)(t->maxy - t->miny) * fh;
        fb_to_ui_f(o->rot, o->lw, o->lh, dx, dy, &u, &v);
        float lx = u - (float)o->box_x, ly = v - (float)o->box_y;
        if (t->s[i].down && !t->s[i].was) {
            int id = 0;
            while (id < 10 && g_finger[id]) id++;
            if (id > 9 || !shown || lx < 0 || ly < 0 || lx >= (float)o->clip || ly >= PAGE_H ||
                (o->frame_mode && !fh_ours_at((int)dx, (int)dy))) { t->s[i].down = 0; continue; }   /* not on our page, or on something MPC shows over it */
            g_finger[id] = 1; t->s[i].id = id; t->s[i].was = 1;
            ss_ui_finger(id, 0, lx, ly);
        } else if (t->s[i].down) { if (lx != t->s[i].lx || ly != t->s[i].ly) ss_ui_finger(t->s[i].id, 1, lx, ly); }
        else { t->s[i].was = 0; g_finger[t->s[i].id] = 0; ss_ui_finger(t->s[i].id, 2, t->s[i].lx, t->s[i].ly); continue; }
        t->s[i].lx = lx; t->s[i].ly = ly;
    }
}
static void touch_read(overlay_t *o, touch_t *t, int shown) {
    struct input_event ev[64];
    for (;;) {
        ssize_t n = read(t->fd, ev, sizeof ev);
        if (n <= 0) {
            if (n < 0 && errno == ENODEV) {   /* the viewer has gone: its fingers lift */
                logf_(o, "touch: \"%s\" gone", t->name);
                for (int i = 0; i < 10; i++) t->s[i].down = 0;
                touch_sync(o, t, shown); close(t->fd); t->fd = -1;
            }
            return;
        }
        for (int k = 0; k < (int)(n / (ssize_t)sizeof ev[0]); k++) {
            int c = ev[k].code, v = ev[k].value;
            if (ev[k].type == EV_ABS && t->mt) {
                if (c == ABS_MT_SLOT) t->slot = v < 0 ? 0 : v > 9 ? 9 : v;
                else if (c == ABS_MT_TRACKING_ID) t->s[t->slot].down = v >= 0;
                else if (c == ABS_MT_POSITION_X) t->s[t->slot].x = v;
                else if (c == ABS_MT_POSITION_Y) t->s[t->slot].y = v;
            } else if (ev[k].type == EV_ABS) { if (c == ABS_X) t->s[0].x = v; else if (c == ABS_Y) t->s[0].y = v; }
            else if (ev[k].type == EV_KEY && c == BTN_TOUCH && !t->mt) t->s[0].down = v != 0;
            else if (ev[k].type == EV_SYN && c == SYN_REPORT) touch_sync(o, t, shown);
        }
    }
}

/* ================================================================ onto the display */
static int is_mark(int u, int v) { return (u < 2 && v < 2) || (u >= PAGE_W - 2 && v >= PAGE_H - 2); }
static void put_rect(overlay_t *o, const uint32_t *land, int rx, int ry, int rw, int rh) {
    ovl_buf_t *b = &o->buf[0];
    long stride = o->frame_mode ? o->pw : (long)(b->pitch / 4);
    uint32_t *d = o->frame_mode ? o->fpx : (uint32_t *)b->map;
    if (!d || !land || rw <= 0 || rh <= 0) return;
    int x0, y0, x1, y1, x2, y2;
    ui_to_fb(o->rot, o->lw, o->lh, o->box_x, o->box_y, &x0, &y0);
    ui_to_fb(o->rot, o->lw, o->lh, o->box_x + 1, o->box_y, &x1, &y1);
    ui_to_fb(o->rot, o->lw, o->lh, o->box_x, o->box_y + 1, &x2, &y2);
    long sa = (long)(y1 - y0) * stride + (x1 - x0), sb = (long)(y2 - y0) * stride + (x2 - x0), base = (long)(y0 - o->pl_y) * stride + (x0 - o->pl_x);
    const int clip = o->frame_mode ? PAGE_W : o->clip;
    /* 32 x 32 blocks: a turned copy row by row misses the cache on every pixel */
    for (int by = ry; by < ry + rh; by += 32) for (int bx = rx; bx < rx + rw; bx += 32) {
        const int ey = by + 32 < ry + rh ? by + 32 : ry + rh, ex = bx + 32 < rx + rw ? bx + 32 : rx + rw;
        for (int i = bx; i < ex; i++) {
            long p = base + (long)i * sa + (long)by * sb;
            const uint32_t *s = land + (size_t)by * PAGE_W + i;
            if (i >= clip) for (int j = by; j < ey; j++, p += sb) d[p] = 0;
            else for (int j = by; j < ey; j++, p += sb, s += PAGE_W) d[p] = *s | 0xFF000000u;
        }
    }
    if (o->frame_mode) {
        for (int v = 0; v < 2; v++) for (int u = 0; u < 2; u++) { d[base + (long)u * sa + (long)v * sb] = 0; d[base + (long)(PAGE_W - 2 + u) * sa + (long)(PAGE_H - 2 + v) * sb] = 0; }   /* MPC's own marker pixels stay */
        int ax, ay, cx, cy;
        ui_to_fb(o->rot, o->lw, o->lh, o->box_x + rx, o->box_y + ry, &ax, &ay);
        ui_to_fb(o->rot, o->lw, o->lh, o->box_x + rx + rw - 1, o->box_y + ry + rh - 1, &cx, &cy);
        fh_paint_current(ax < cx ? ax : cx, ay < cy ? ay : cy, abs(ax - cx) + 1, abs(ay - cy) + 1);
    }
    (void)is_mark;
}
static int plane_still_ours(overlay_t *o, uint32_t fb_id) {
    struct drm_mode_get_plane gp;
    memset(&gp, 0, sizeof gp);
    gp.plane_id = o->plane_id;
    if (xioctl(o->fd, DRM_IOCTL_MODE_GETPLANE, &gp)) return 1;
    int ok = gp.fb_id == fb_id && gp.crtc_id == o->crtc_id;
    if (o->has_zpos && o->zpos_max) {
        uint64_t z = 0; uint32_t pid = 0;
        if (get_prop_u64(o->fd, o->plane_id, DRM_MODE_OBJECT_PLANE, "zpos", &z, &pid, NULL, NULL) == 1 && z != o->zpos_max) {
            struct drm_mode_obj_set_property sp = {.value = o->zpos_max, .prop_id = pid, .obj_id = o->plane_id, .obj_type = DRM_MODE_OBJECT_PLANE};
            xioctl(o->fd, DRM_IOCTL_MODE_OBJ_SETPROPERTY, &sp);
            ok = 0;
        }
    }
    return ok;
}
static int frame_check(void *ctx, const uint8_t *map, uint32_t pitch, uint32_t w, uint32_t h, uint32_t fmt) {
    overlay_t *o = ctx; fbmap_t m;
    memset(&m, 0, sizeof m);
    m.map = (uint8_t *)map; m.pitch = pitch; m.w = w; m.h = h; m.fmt = fmt;
    return page_known(&m, o) == o->page && o->page >= 0;
}
static overlay_t *g_log_ovl;
static void frame_log(const char *msg) { if (g_log_ovl) logf_(g_log_ovl, "%s", msg); }

/* ================================================================ the thread */
static volatile int g_stop;
static int g_run;
static pthread_t g_th;
static pthread_mutex_t g_mx = PTHREAD_MUTEX_INITIALIZER;
static int frame_start(overlay_t *o) {
    g_log_ovl = o;
    if (o->no_frame || !o->primary || fh_install(frame_log)) return 0;
    fh_target(o->fd, o->crtc_id, o->primary);
    o->frame_mode = 1; o->clip = PAGE_W;
    return 1;
}
static double now_ms(void) { struct timespec ts; clock_gettime(CLOCK_MONOTONIC, &ts); return ts.tv_sec * 1e3 + ts.tv_nsec / 1e6; }

static void *screen_thread(void *arg) {
    (void)arg;
    overlay_t *o = calloc(1, sizeof *o);
    touch_t t[NTD];
    memset(t, 0, sizeof t);
    for (int i = 0; i < NTD; i++) t[i].fd = -1;
    if (!o) return NULL;
    setpriority(PRIO_PROCESS, (id_t)syscall(SYS_gettid), 5);   /* the sound comes first */
    o->fd = -1; o->page = -1; o->id = -1; o->clip = PAGE_W; o->bufd = PAGE_W;
    int tries = 0;
    while (!g_stop && drm_setup(o)) {
        for (int i = 0; i < 2; i++) destroy_buffer(o, &o->buf[i]);
        if (++tries >= 3) { logf_(o, "giving up: the pages can't be shown"); goto done; }
        for (int i = 0; i < 30 && !g_stop; i++) usleep(100000);
    }
    if (g_stop) goto done;
    /* into MPC's own picture on every machine: the display shows it and so does a remote viewer, which only sees that picture. The spare layer
     * is what is left when that can't be done */
    logf_(o, "live: %s", frame_start(o) ? "the pages go into MPC's own picture" : "the pages go on the spare layer");
    int shown = 0, looks = 0, all = 1, fails = 0, page_was = -1, clip_was = PAGE_W;
    unsigned geom_seen = ~0u, fpx_geom = ~0u;
    double last_look = 0, last_draw = 0, last_check = 0;
    long retaken = 0, flips0 = 0, com0 = 0, pai0 = 0;
    double shown_at = 0; int nopaint = 0;
    while (!g_stop) {
        struct pollfd pf[NTD];
        for (int i = 0; i < NTD; i++) pf[i] = (struct pollfd){.fd = t[i].fd, .events = POLLIN};
        if (poll(pf, NTD, 5) > 0) for (int i = 0; i < NTD; i++) if (t[i].fd >= 0 && pf[i].revents) touch_read(o, &t[i], shown);
        double now = now_ms();
        touch_watch(o, t, now);
        if (now - last_look >= (shown ? 33 : 100)) {
            locate(o, !shown && (looks++ % 5) == 0);
            last_look = now;
            if (o->page != page_was) { page_was = o->page; all = 1; logf_(o, "page %d, track id %d", o->page, o->id); }
            if (o->clip != clip_was) { clip_was = o->clip; all = 1; }
        }
        if (o->page < 0 || o->fmt_unknown || !o->have_page) {
            if (shown) { if (!o->frame_mode) set_plane(o, 0, 0, 0); shown = 0; ss_ui_frame(-1, -1, now, 0, NULL, 0); }
            continue;
        }
        if (shown && !o->frame_mode && now - last_check >= 10) {
            last_check = now;
            if (!plane_still_ours(o, o->buf[0].fb_id)) {
                if (++retaken <= 20 || retaken % 500 == 0) logf_(o, "MPC took the plane back (%ld times): set again", retaken);
                set_plane(o, o->buf[0].fb_id, o->pl_x, o->pl_y);
                if (retaken >= 3 && o->primary && !o->no_frame) {
                    if (frame_start(o)) {
                        set_plane(o, 0, 0, 0);
                        shown = 0; all = 1; fpx_geom = ~0u;
                        logf_(o, "frame mode: painted into MPC's picture from now on");
                    } else logf_(o, "frame mode not possible: staying on the plane");
                }
            }
        }
        if (o->frame_mode && fpx_geom != o->geom) {
            fh_unpublish();
            free(o->fpx);
            o->fpx = calloc((size_t)o->pw * o->ph, 4);
            if (!o->fpx) { logf_(o, "frame mode: no memory"); break; }
            fh_publish_shared(o->fpx, o->pl_x, o->pl_y, o->pw, o->ph, frame_check, o);
            fpx_geom = o->geom; all = 1;
        }
        if (o->frame_mode && shown && now - shown_at > 1500) {   /* does it work here? MPC's new pictures must pass through us, and ours must be in them */
            long com, pai; fh_stats(&com, &pai);
            /* nothing moved on the page or on MPC's side (no OS loaded yet, say): that is no fault, so paint once more and see */
            if (pai == pai0) { fh_paint_current(o->pl_x, o->pl_y, o->pw, o->ph); fh_stats(&com, &pai); if (pai == pai0 && ++nopaint < 4) { shown_at = now - 1000; continue; } }
            if (pai != pai0) nopaint = 0;
            if (pai == pai0 || (com == com0 && o->flips - flips0 >= 4)) {
                logf_(o, "MPC's picture can't be painted here (%ld pictures, %ld caught, %ld painted): the spare layer instead", o->flips - flips0, com - com0, pai - pai0);
                fh_unpublish(); fh_target(-1, 0, 0);
                o->frame_mode = 0; o->no_frame = 1; shown = 0; all = 1;
            } else if (com != com0) shown_at = 1e18;   /* it does */
        }
        if (now - last_draw < 33) continue;                    /* at most 30 pictures a second */
        if (o->geom != geom_seen || !shown) all = 1;
        ss_rect r[64];
        int n = ss_ui_frame(o->id, o->page, now, all, r, 64);
        last_draw = now;
        if (!n && !all) continue;
        if (!o->no_vblank && !o->frame_mode) {
            union drm_wait_vblank wv;
            memset(&wv, 0, sizeof wv);
            wv.request.type = _DRM_VBLANK_RELATIVE | (o->crtc_index ? (unsigned)(o->crtc_index << _DRM_VBLANK_HIGH_CRTC_SHIFT) & _DRM_VBLANK_HIGH_CRTC_MASK : 0);
            wv.request.sequence = 1;
            if (xioctl(o->fd, DRM_IOCTL_WAIT_VBLANK, &wv)) { o->no_vblank = 1; logf_(o, "WAIT_VBLANK: %s (drawing without it)", strerror(errno)); }
        }
        for (int k = 0; k < n; k++) put_rect(o, ss_ui_px(), r[k].x, r[k].y, r[k].w, r[k].h);
        if (o->frame_mode) { if (!shown && shown_at < 1e17) { shown_at = now; flips0 = o->flips; fh_stats(&com0, &pai0); } shown = 1; all = 0; geom_seen = o->geom; continue; }
        if (!shown || o->geom != geom_seen) {
            if (set_plane(o, o->buf[0].fb_id, o->pl_x, o->pl_y)) {
                if (++fails == 1 || fails % 300 == 0) logf_(o, "SETPLANE: %s (%d so far)", strerror(errno), fails);
                if (errno == EACCES || errno == EPERM) { logf_(o, "not the display's master: no pages"); break; }
                shown = 0;
            } else { shown = 1; logf_(o, "shown: plane at %d,%d, %dx%d", o->pl_x, o->pl_y, o->pw, o->ph); }
            geom_seen = o->geom;
        }
        all = 0;
    }
    if (o->fd >= 0) set_plane(o, 0, 0, 0);
    if (o->frame_mode) { fh_unpublish(); fh_target(-1, 0, 0); }
done:
    for (int i = 0; i < 2; i++) destroy_buffer(o, &o->buf[i]);
    for (int i = 0; i < NTD; i++) if (t[i].fd >= 0) close(t[i].fd);
    memset(g_finger, 0, sizeof g_finger);
    logf_(o, "stopped");
    free(o->fpx); free(o);
    return NULL;
}
void screen_start(void) {
    pthread_mutex_lock(&g_mx);
    if (!g_run && !access("/proc/self/fd", R_OK) && !getenv("BLUE_NO_SCREEN")) { g_stop = 0; if (!pthread_create(&g_th, NULL, screen_thread, NULL)) g_run = 1; }
    pthread_mutex_unlock(&g_mx);
}
void screen_stop(void) {
    pthread_mutex_lock(&g_mx);
    if (g_run) { g_stop = 1; pthread_join(g_th, NULL); g_run = 0; }
    pthread_mutex_unlock(&g_mx);
}
