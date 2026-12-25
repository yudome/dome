void *vd_open(const char *path, int hardware) { return 0; }
void vd_close(void *film) {}
int vd_seek(void *film, double seconds) { return -1; }
double vd_duration(void *film) { return 0; }
double vd_fps(void *film) { return 0; }
void *film_frame(void *film, double *at, int *end) { return 0; }
void film_size(const void *frame, int *wide, int *high) {}
int film_paint(void *frame, unsigned char *rgba, int wide, int high) { return -1; }
int pam_start_confdir(const char *service, const char *user, const void *talk, const char *folder, void **handle) { return 4; }
