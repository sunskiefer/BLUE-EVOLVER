#include <stdarg.h>
#include <stdio.h>
#include "blue.h"
void ss_log_line(const char *s);
void ss_log(const char *fmt, ...) { char t[700]; va_list a; va_start(a, fmt); vsnprintf(t, sizeof t, fmt, a); va_end(a); ss_log_line(t); }
