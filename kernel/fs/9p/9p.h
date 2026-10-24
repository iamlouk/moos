/* moosk 9p module */
#ifndef FS_9P_H
#define FS_9P_H

#include "dtb.h"

/* mount the 9p share named by /chosen/moos,default-mount, if present */
void fs9p_auto_mount(const struct dtb_node *root);

#endif /* FS_9P_H */
