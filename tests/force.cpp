/* a pretend Force around the packaged ARM plugin, screen and touch included (run under qemu): an 800 x 1280 display turned as the Force's, MPC
 * drawing into two pictures in turn, the ILI2117 touchscreen (0..2048) and the second touchscreen a remote viewer brings when it connects.
 * force <plugin.so> <force_mpc.so> <dir with pageN.raw> <mode>   mode: picture | copy (MPC copies its last picture into the next) | layer (no call
 * can be caught) | unseen (MPC's calls pass by). What a viewer gets is MPC's picture alone, without the spare layer */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>
#include <linux/input.h>
#include <drm/drm.h>
#include <drm/drm_mode.h>
#include <drm/drm_fourcc.h>
#include <string>
#include <vector>
struct AE { int32_t magic; intptr_t (*disp)(AE*,int32_t,int32_t,intptr_t,void*,float); void (*proc)(AE*,float**,float**,int32_t); void (*setP)(AE*,int32_t,float); float (*getP)(AE*,int32_t); int32_t nProg,nPar,nIn,nOut,flags; intptr_t r1,r2; int32_t d,rq,oq; float io; void*obj,*user; int32_t uid,ver; void (*rep)(AE*,float**,float**,int32_t); char pad[64]; };
struct TI { double samplePos,sampleRate,nano,ppq,tempo,bar,cs,ce; int32_t n,dn,so,sf,sn,flags; };
static TI ti; static bool play = false; static AE* a; static float L[512], R[512];
static intptr_t master (AE*,int32_t op,int32_t,intptr_t,void*,float) { if (op == 1) return 2400; if (op == 7) { ti.flags = (1<<9)|(1<<10)|(play?2:0); return (intptr_t) &ti; } return 0; }
static int PIC[2], DUMB, CARD, TP[2], VP[2]; static volatile int viewer = 0, front = 0, ov = 0; static uint32_t* pic[2]; static uint32_t* lay; static int layPitch;
extern "C" {
static int realOpen (const char* p, int f, int m) { return (int) syscall (SYS_openat, AT_FDCWD, p, f | O_LARGEFILE, m); }
static int fakeOpen (const char* p, int f, int m) { if (! strcmp (p, "/dev/input/event0")) return dup (TP[0]); if (viewer && ! strcmp (p, "/dev/input/event5")) return dup (VP[0]); if (! strncmp (p, "/dev/input", 10)) { errno = ENOENT; return -1; } return realOpen (p, f, m); }
__attribute__((visibility("default"))) int open (const char* p, int f, ...) { va_list v; va_start (v, f); int m = va_arg (v, int); va_end (v); return fakeOpen (p, f, m); }
__attribute__((visibility("default"))) int open64 (const char* p, int f, ...) { va_list v; va_start (v, f); int m = va_arg (v, int); va_end (v); return fakeOpen (p, f, m); }
__attribute__((visibility("default"))) ssize_t readlink (const char* p, char* b, size_t n) { int fd = -1; if (sscanf (p, "/proc/self/fd/%d", &fd) == 1 && fd == CARD) { memcpy (b, "/dev/dri/card1", 14); return 14; } return syscall (SYS_readlinkat, AT_FDCWD, p, b, n); }
static void* mm (void* x, size_t l, int pr, int fl, int fd, off64_t o)
{
    if (fd == CARD) { fd = o == 0x1000000 ? PIC[0] : o == 0x2000000 ? PIC[1] : DUMB; o = 0; }
#ifdef __aarch64__
    return (void*) syscall (SYS_mmap, x, l, pr, fl, fd, o);
#else
    return (void*) syscall (SYS_mmap2, x, l, pr, fl, fd, (long) (o >> 12));
#endif
}
__attribute__((visibility("default"))) void* mmap (void* x, size_t l, int pr, int fl, int fd, off_t o) { return mm (x, l, pr, fl, fd, o); }
__attribute__((visibility("default"))) void* mmap64 (void* x, size_t l, int pr, int fl, int fd, off64_t o) { return mm (x, l, pr, fl, fd, o); }
static int inputDir (const char* p, struct stat64* s) { if (strcmp (p, "/dev/input")) return 0; memset (s, 0, sizeof *s); s->st_mtim.tv_sec = 100 + viewer; return 1; }
#ifndef __aarch64__
__attribute__((visibility("default"))) int __xstat64 (int, const char* p, struct stat64* s) { return inputDir (p, s) ? 0 : (int) syscall (SYS_stat64, p, s); }
#else
__attribute__((visibility("default"))) int stat64 (const char* p, struct stat64* s) { return inputDir (p, s) ? 0 : (int) syscall (SYS_newfstatat, AT_FDCWD, p, s, 0); }
__attribute__((visibility("default"))) int stat (const char* p, struct stat* s) { return stat64 (p, (struct stat64*) s); }
#endif
static bool isTouch (int fd);
static int touchStat (int fd, struct stat64* s) { if (! isTouch (fd)) return 0; memset (s, 0, sizeof *s); s->st_mode = S_IFCHR | 0600; char b[64], l[64] = "", m[64] = ""; snprintf (b, sizeof b, "/proc/self/fd/%d", fd); syscall (SYS_readlinkat, AT_FDCWD, b, l, sizeof l - 1); snprintf (b, sizeof b, "/proc/self/fd/%d", TP[0]); syscall (SYS_readlinkat, AT_FDCWD, b, m, sizeof m - 1); s->st_rdev = strcmp (l, m) ? 13 * 256 + 69 : 13 * 256 + 64; return 1; }
#ifndef __aarch64__
__attribute__((visibility("default"))) int __fxstat64 (int, int fd, struct stat64* s) { return touchStat (fd, s) ? 0 : (int) syscall (SYS_fstat64, fd, s); }
#else
__attribute__((visibility("default"))) int fstat64 (int fd, struct stat64* s) { return touchStat (fd, s) ? 0 : (int) syscall (SYS_fstat, fd, s); }
__attribute__((visibility("default"))) int fstat (int fd, struct stat* s) { return fstat64 (fd, (struct stat64*) s); }
#endif
static int prop (struct drm_mode_get_property* x) { strcpy (x->name, x->prop_id == 6 ? "type" : "FB_ID"); return 0; }
static bool isTouch (int fd) { struct stat64 s; char b[64]; ssize_t n; snprintf (b, sizeof b, "/proc/self/fd/%d", fd); char l[64]; n = syscall (SYS_readlinkat, AT_FDCWD, b, l, sizeof l); (void) s; return n > 5 && ! strncmp (l, "pipe:", 5); }
__attribute__((visibility("default"))) int ioctl (int fd, unsigned long r, ...)
{
    va_list v; va_start (v, r); void* q = va_arg (v, void*); va_end (v);
    if (_IOC_TYPE (r) == 'E')
    {
        if (! isTouch (fd)) { errno = ENOTTY; return -1; } unsigned nr = _IOC_NR (r);
        if (nr == 0x06) { strcpy ((char*) q, "touch"); return 6; }
        if (nr == 0x09) { ((uint8_t*) q)[0] = 1 << INPUT_PROP_DIRECT; return 0; }
        if (nr == 0x20 + EV_ABS) { for (int c : { ABS_X, ABS_Y, ABS_MT_SLOT, ABS_MT_POSITION_X, ABS_MT_POSITION_Y, ABS_MT_TRACKING_ID }) ((uint8_t*) q)[c / 8] |= 1 << (c % 8); return 0; }
        if (nr >= 0x40 && nr < 0x80) { auto* i = (struct input_absinfo*) q; memset (i, 0, sizeof *i); i->maximum = 2048; return 0; } return -1;
    }
    if (fd != CARD) { errno = ENOTTY; return -1; }
    switch (r)
    {
    case DRM_IOCTL_MODE_GETRESOURCES: { auto* x = (struct drm_mode_card_res*) q; if (x->crtc_id_ptr) *(uint32_t*) (uintptr_t) x->crtc_id_ptr = 37; x->count_crtcs = 1; return 0; }
    case DRM_IOCTL_MODE_GETCRTC: { auto* x = (struct drm_mode_crtc*) q; x->fb_id = 50 + front; x->mode.hdisplay = 800; x->mode.vdisplay = 1280; return 0; }
    case DRM_IOCTL_MODE_GETPLANERESOURCES: { auto* x = (struct drm_mode_get_plane_res*) q; if (x->plane_id_ptr) { ((uint32_t*) (uintptr_t) x->plane_id_ptr)[0] = 35; ((uint32_t*) (uintptr_t) x->plane_id_ptr)[1] = 38; } x->count_planes = 2; return 0; }
    case DRM_IOCTL_MODE_GETPLANE: { auto* x = (struct drm_mode_get_plane*) q; x->possible_crtcs = 1; if (x->plane_id == 35) { x->crtc_id = 37; x->fb_id = 50 + front; } else { x->crtc_id = ov ? 37 : 0; x->fb_id = ov; } if (x->format_type_ptr) ((uint32_t*) (uintptr_t) x->format_type_ptr)[0] = DRM_FORMAT_ARGB8888; x->count_format_types = 1; return 0; }
    case DRM_IOCTL_MODE_OBJ_GETPROPERTIES: { auto* x = (struct drm_mode_obj_get_properties*) q; if (x->props_ptr && x->count_props >= 2) { auto* p = (uint32_t*) (uintptr_t) x->props_ptr; auto* w = (uint64_t*) (uintptr_t) x->prop_values_ptr; p[0] = 6; p[1] = 7; w[0] = x->obj_id == 35; w[1] = 0; } x->count_props = 2; return 0; }
    case DRM_IOCTL_MODE_GETPROPERTY: return prop ((struct drm_mode_get_property*) q);
    case DRM_IOCTL_MODE_CREATE_DUMB: { auto* x = (struct drm_mode_create_dumb*) q; x->handle = 103; x->pitch = x->width * 4; x->size = (uint64_t) x->pitch * x->height; layPitch = (int) x->width; if (ftruncate (DUMB, (off_t) x->size)) return -1; lay = (uint32_t*) mm (0, x->size, 3, MAP_SHARED, DUMB, 0); return 0; }
    case DRM_IOCTL_MODE_ADDFB2: ((struct drm_mode_fb_cmd2*) q)->fb_id = 60; return 0;
    case DRM_IOCTL_MODE_MAP_DUMB: { auto* x = (struct drm_mode_map_dumb*) q; x->offset = (uint64_t) (x->handle - 100) << 24; return 0; }
    case DRM_IOCTL_MODE_SETPLANE: ov = (int) ((struct drm_mode_set_plane*) q)->fb_id; return 0;
    case DRM_IOCTL_MODE_GETFB2: { auto* x = (struct drm_mode_fb_cmd2*) q; x->width = 800; x->height = 1280; x->pitches[0] = 3200; x->handles[0] = x->fb_id - 50 + 101; x->pixel_format = DRM_FORMAT_XRGB8888; return 0; }
    case DRM_IOCTL_PRIME_HANDLE_TO_FD: { auto* x = (struct drm_prime_handle*) q; x->fd = dup (PIC[x->handle - 101]); return 0; }
    case DRM_IOCTL_MODE_ATOMIC: { auto* x = (struct drm_mode_atomic*) q; front = (int) *(uint64_t*) (uintptr_t) x->prop_values_ptr - 50; return 0; }
    default: return 0;
    }
}
}
// ---- MPC: its own drawing (land), put into the picture not on the display, then shown
static uint32_t land[800 * 1280]; static std::string mode, dir; static int (*show) (int, uint32_t); struct Rc { int x, y, w, h; }; static std::vector<Rc> older;
static void put (uint32_t* d, Rc r) { for (int y = r.y; y < r.y + r.h; ++y) for (int x = r.x; x < r.x + r.w; ++x) d[(1279 - x) * 800 + y] = land[y * 1280 + x]; }
static void commit (std::vector<Rc> now)
{
    const int b = 1 - front; if (mode == "copy") memcpy (pic[b], pic[front], 800 * 1280 * 4); else for (auto& r : older) put (pic[b], r);
    for (auto& r : now) put (pic[b], r); older = now;
    if (mode == "unseen") front = b; else show (CARD, (uint32_t) (50 + b));
}
static uint32_t seen (int x, int y, bool layer) { const int fx = y + 86, fy = 1279 - x; if (layer && ov && lay) { uint32_t c = lay[(fy - 0) * layPitch + fx - 86]; if (c >> 24) return c & 0xffffff; } return pic[front][fy * 800 + fx] & 0xffffff; }
static std::vector<uint32_t> shot (bool layer) { std::vector<uint32_t> o (1280 * 628); for (int y = 0; y < 628; ++y) for (int x = 0; x < 1280; ++x) o[(size_t) (y * 1280 + x)] = seen (x, y, layer); return o; }
static long diff (const std::vector<uint32_t>& a, const std::vector<uint32_t>& b, Rc r = { 0, 0, 1280, 628 }) { long n = 0; for (int y = r.y; y < r.y + r.h; ++y) for (int x = r.x; x < r.x + r.w; ++x) n += a[(size_t) (y * 1280 + x)] != b[(size_t) (y * 1280 + x)]; return n; }
static void ppm (const char* n, const std::vector<uint32_t>& s) { FILE* f = fopen (n, "wb"); fprintf (f, "P6 1280 628 255\n"); for (auto c : s) { fputc (c >> 16 & 255, f); fputc (c >> 8 & 255, f); fputc (c & 255, f); } fclose (f); }
static void run (int ms) { float* o[2] = { L, R }; for (int k = 0; k < ms / 3; ++k) { a->rep (a, o, o, 128); if (play) ti.ppq += 128 * ti.tempo / 60 / 44100; usleep (2900); } }
static void ev (int fd, int t, int c, int v) { struct input_event e; memset (&e, 0, sizeof e); e.type = (uint16_t) t; e.code = (uint16_t) c; e.value = v; if (write (fd, &e, sizeof e) < 0) perror ("write"); }
static void down (int fd, float px, float py) { static int id = 1; ev (fd, 3, ABS_MT_TRACKING_ID, id++); ev (fd, 3, ABS_MT_POSITION_X, (int) ((py + 86.5f) / 800 * 2048)); ev (fd, 3, ABS_MT_POSITION_Y, (int) ((1279.5f - px) / 1280 * 2048)); ev (fd, 1, BTN_TOUCH, 1); ev (fd, 0, 0, 0); }
static void up (int fd) { ev (fd, 3, ABS_MT_TRACKING_ID, -1); ev (fd, 1, BTN_TOUCH, 0); ev (fd, 0, 0, 0); }
static void tap (int fd, float x, float y) { down (fd, x, y); run (80); up (fd); run (260); }
static int fails = 0; static void ok (bool c, const std::string& w) { printf ("%s  %s\n", c ? "PASS" : "FAIL", w.c_str()); fflush (stdout); if (! c) ++fails; }
static void page (int p) { FILE* f = fopen ((dir + "/page" + std::to_string (p) + ".raw").c_str(), "rb"); if (! f || fread (land, 4, 1280 * 800, f) != 1280 * 800) exit (3); fclose (f); commit ({ { 0, 0, 1280, 800 } }); run (40); commit ({ { 0, 0, 1280, 800 } }); run (900); }
int main (int, char** v)
{
    dir = v[3]; mode = v[4]; if (pipe2 (TP, O_NONBLOCK) || pipe2 (VP, O_NONBLOCK)) return 2; CARD = memfd_create ("card", 0); DUMB = memfd_create ("d", 0);
    for (int i = 0; i < 2; ++i) { PIC[i] = memfd_create ("p", 0); if (ftruncate (PIC[i], 800 * 1280 * 4)) return 2; pic[i] = (uint32_t*) mm (0, 800 * 1280 * 4, 3, MAP_SHARED, PIC[i], 0); }
    if (mode == "layer") show = [] (int, uint32_t fb) { front = (int) fb - 50; return 0; }; else { void* m = dlopen (v[2], RTLD_NOW); if (! m) { puts (dlerror()); return 2; } show = (int (*) (int, uint32_t)) dlsym (m, "mpc_show"); }
    void* h = dlopen (v[1], RTLD_NOW); if (! h) { puts (dlerror()); return 2; } ti.tempo = 124; ti.sampleRate = 44100; a = ((AE* (*) (void*)) dlsym (h, "VSTPluginMain")) ((void*) master); if (! a) return 2;
    run (300); page (0); if (mode == "unseen") for (int i = 0; i < 12; ++i) { commit ({ { 0, 0, 50, 50 } }); run (250); }
    const bool vis = mode == "picture" || mode == "copy"; auto look = [&] { return shot (! vis); };   // in the picture modes only what a viewer sees counts
    if (vis) ok (! ov, "nothing on the spare layer"); else ok (ov, "the spare layer is used");
    struct T { int pg; const char* n; float x, y; Rc r; };
    static const T t[] {
        { 0, "HOME init", 840, 40, { 0, 330, 1280, 298 } },
        { 0, "HOME next", 412, 153, { 0, 80, 1280, 548 } },
        { 1, "PROGRAMS bank", 1232, 36, { 620, 8, 632, 56 } },
        { 1, "PROGRAMS name opens", 1046, 558, { 0, 0, 1280, 628 } },
        { 2, "OSC 1-2 p65", 156, 498, { 28, 470, 148, 56 } },
        { 5, "FILTER model", 1232, 116, { 862, 86, 390, 60 } },
        { 9, "LFO p41", 380, 180, { 130, 150, 270, 60 } },
        { 12, "SEQ tdst", 816, 112, { 446, 82, 390, 60 } },
        { 12, "SEQ srnd", 1232, 582, { 28, 190, 1224, 230 } },
        { 13, "FX p34", 1110, 428, { 940, 400, 190, 56 } },
        { 15, "SETUP osfile opens", 1232, 126, { 0, 0, 1280, 628 } } };
    for (int who = 0; who < 2; ++who)
    {
        if (who) { viewer = 1; run (1600); } const int fd = who ? VP[1] : TP[1]; int pg = -1; const std::string w = who ? "viewer: " : "finger: ";
        for (auto& q : t)
        {
            if (! q.r.w) { pg = -1; continue; } const bool opens = strstr (q.n, "open") || strstr (q.n, "list"); if (q.pg != pg) page (pg = q.pg);
            auto b = look(); tap (fd, q.x, q.y); if (opens) run (500); auto c = look(); const long n = diff (b, c, q.r); ok (n > (opens ? 60000 : 60), w + "page " + std::to_string (q.pg + 1) + ", " + q.n + " (" + std::to_string (n) + " pixels changed)");
            if (opens) { if (! who) ppm ((dir + "/open" + std::to_string (q.pg + 1) + ".ppm").c_str(), c); page (pg); }
        }
        // both at once: a finger holds while the viewer taps
        if (who) { page (2); down (TP[1], 640, 340); run (60); auto b = look(); tap (VP[1], 156, 498); auto c = look(); up (TP[1]); run (100); ok (diff (b, c, { 28, 470, 148, 56 }) > 60, "the viewer and a finger at the same time"); }
    }
    // every page as a viewer gets it
    for (int p = 0; p < 16; ++p) { page (p); auto s = look(); long key = 0; for (auto c : s) key += c == 0x060e04; ok (key < 200, "page " + std::to_string (p + 1) + " fully drawn (" + std::to_string (key) + " bare pixels)"); ppm ((dir + "/" + mode + std::to_string (p + 1) + ".ppm").c_str(), s); }
    if (vis)
    {   // a knob turned: MPC draws its (empty) knob again every time; nothing may flash or stay bare
        page (1); long worst = 0; for (int i = 0; i < 40; ++i) { a->setP (a, 4, .3f + .01f * (float) i); commit ({ { 10, 424, 206, 206 } }); auto s = look(); long key = 0; for (auto c : s) key += c == 0x060e04; if (key > worst) worst = key; run (20); } ok (worst < 200, "no bare picture is ever shown while a knob turns (worst " + std::to_string (worst) + " pixels)");
        run (300); auto whole = look();
        std::vector<uint32_t> keep (land, land + 1280 * 800); for (int y = 86; y < 714; ++y) for (int x = 1028; x < 1280; ++x) land[y * 1280 + x] = 0xff303030u + (uint32_t) (x & 7); Rc pan { 1028, 86, 252, 628 };
        for (int i = 0; i < 4; ++i) { commit ({ pan }); run (120); } auto cov = look(); long bad = 0; for (int y = 0; y < 628; ++y) for (int x = 0; x < 1280; ++x) bad += x >= 1028 ? cov[(size_t) (y * 1280 + x)] != 0x303030u + (uint32_t) (x & 7) : 0;
        ok (! bad && diff (whole, cov, { 0, 330, 1028, 298 }) == 0, "MPC's Q-Link panel stays on top, the page stays whole beside it"); auto b1 = look(); tap (TP[1], 1060, 160); ok (diff (b1, look(), { 0, 0, 1028, 628 }) < 60, "a finger on MPC's panel does not press what is under it");
        memcpy (land, keep.data(), sizeof land); for (int i = 0; i < 3; ++i) { commit ({ pan }); run (120); } ok (diff (whole, look(), { 0, 330, 1280, 298 }) == 0, "the page is whole again when the panel goes");
        run (300); struct timespec x, y; clock_gettime (CLOCK_MONOTONIC, &x); for (int i = 0; i < 50; ++i) commit ({ { 10, 424, 206, 206 } }); clock_gettime (CLOCK_MONOTONIC, &y); printf ("  one of MPC's pictures with a knob redrawn: %.2f ms in the emulator\n", ((double) (y.tv_sec - x.tv_sec) * 1e3 + (double) (y.tv_nsec - x.tv_nsec) / 1e6) / 50);
    }
    a->disp (a, 1, 0, 0, 0, 0); printf ("%s\n", fails ? "FAILED" : "ALL PASS"); return fails;
}
