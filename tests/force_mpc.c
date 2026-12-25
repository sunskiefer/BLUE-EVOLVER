/* stands for MPC's display library: its ioctl calls are the ones the plugin's hook must catch */
#include <stdint.h>
#include <string.h>
#include <sys/ioctl.h>
#include <drm/drm.h>
#include <drm/drm_mode.h>
int mpc_show(int fd, uint32_t fb) {
    uint32_t obj = 35, n = 1, prop = 7; uint64_t val = fb; struct drm_mode_atomic a; memset(&a, 0, sizeof a);
    a.count_objs = 1; a.objs_ptr = (uintptr_t)&obj; a.count_props_ptr = (uintptr_t)&n; a.props_ptr = (uintptr_t)&prop; a.prop_values_ptr = (uintptr_t)&val;
    return ioctl(fd, DRM_IOCTL_MODE_ATOMIC, &a);
}
