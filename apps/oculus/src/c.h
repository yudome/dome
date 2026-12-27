#define GL_GLEXT_PROTOTYPES 1
#include <SDL3/SDL.h>
#include <SDL3/SDL_opengl.h>
#include <mpv/client.h>
#include <mpv/render_gl.h>
#include <ft2build.h>
#include FT_FREETYPE_H
#include <libavformat/avformat.h>
#include <libavcodec/avcodec.h>
#include <libswscale/swscale.h>
#include <libavutil/imgutils.h>
#include <pthread.h>
#include <sys/resource.h>
#ifdef __APPLE__
#include <objc/runtime.h>
#include <pthread/qos.h>
#endif
#ifdef __linux__
#include <systemd/sd-bus.h>
#include <fontconfig/fontconfig.h>
#include <poll.h>
#include <unistd.h>
#include <time.h>
#endif
