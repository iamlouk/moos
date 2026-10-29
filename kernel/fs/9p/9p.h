/* moosk 9p module */
#ifndef FS_9P_H
#define FS_9P_H

#include "dtb.h"

#ifdef __cplusplus
namespace moos {

/* mount the 9p share named by /chosen/moos,default-mount, if present */
void fs9p_auto_mount(const struct dtb_node *root);

} /* namespace moos */
#endif

#endif /* FS_9P_H */
