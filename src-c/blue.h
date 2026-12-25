/* BLUE-EVOLVER: the seam between the screen thread (screen.c) and the pages (plugin/src/ui.rs). MPC OS port by L'Cronx. */
#pragma once
#include <stdint.h>
#define PAGE_W 1280
#define PAGE_H 628
#define NPAGES 16
#define NIDS 8              /* instances that can be told apart on the display (the id picture in the page's corner) */
void ss_log(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
typedef struct { int x, y, w, h; } ss_rect;
/* draws what changed on that page into ss_ui_px(); returns the number of changed rectangles. page -1: nothing is shown */
int ss_ui_frame(int id, int page, double now_ms, int all, ss_rect *out, int max);
const uint32_t *ss_ui_px(void);
void ss_ui_finger(int finger, int phase, float x, float y);   /* phase 0 down, 1 move, 2 up; page pixels */
void screen_start(void);
void screen_stop(void);
