#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/dma-buf.h>
#include <linux/udmabuf.h>
#include <stdarg.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <unistd.h>
static int is_dev(const char *p) { return p && !strcmp(p, "/dev/udmabuf"); }
#define OPEN(name) \
int name(const char *p, int f, ...) { \
	static int (*real)(const char *, int, ...); mode_t m = 0; va_list a; \
	if (f & (O_CREAT | __O_TMPFILE)) { va_start(a, f); m = va_arg(a, int); va_end(a); } \
	if (is_dev(p)) return memfd_create("udmabuf-stand-in", MFD_CLOEXEC); \
	if (!real) real = dlsym(RTLD_NEXT, #name); \
	return real(p, f, m); }
OPEN(open)
OPEN(open64)
int ioctl(int fd, unsigned long req, ...) {
	static int (*real)(int, unsigned long, void *); va_list a; void *arg;
	va_start(a, req); arg = va_arg(a, void *); va_end(a);
	if (req == UDMABUF_CREATE) {
		struct udmabuf_create *c = arg;
		if (c->offset) { errno = EINVAL; return -1; }
		return fcntl(c->memfd, F_DUPFD_CLOEXEC, 0);
	}
	if (!real) real = dlsym(RTLD_NEXT, "ioctl");
	int r = real(fd, req, arg);
	if (r < 0 && errno == ENOTTY && req == DMA_BUF_IOCTL_SYNC) return 0;
	return r;
}
