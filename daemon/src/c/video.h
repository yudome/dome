#pragma once

struct AVFrame;

typedef struct vdec vdec;

vdec *vd_open(const char *path, int hw);
void vd_close(vdec *vd);
int vd_next(vdec *vd, struct AVFrame **frame, double *pts);
int vd_seek(vdec *vd, double seconds);
double vd_fps(vdec *vd);
