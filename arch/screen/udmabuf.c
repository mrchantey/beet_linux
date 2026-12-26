// Preloaded into the emulator on a machine with no /dev/udmabuf, ie a cloud runner: a guest's gpu
// asks for a dma-buf of the guest's memory, and a renderer that is itself a program only ever maps
// it, which the memory's own descriptor answers as well. A test's tool, never shipped.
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

#define OPEN(name) \
int name(const char *path, int flags, ...) { \
	static int (*real)(const char *, int, ...); \
	mode_t mode = 0; \
	if (flags & (O_CREAT | __O_TMPFILE)) { \
		va_list args; \
		va_start(args, flags); \
		mode = va_arg(args, int); \
		va_end(args); \
	} \
	if (path && !strcmp(path, "/dev/udmabuf")) return memfd_create("udmabuf", MFD_CLOEXEC); \
	if (!real) real = dlsym(RTLD_NEXT, #name); \
	return real(path, flags, mode); \
}
OPEN(open)
OPEN(open64)

int ioctl(int file, unsigned long request, ...) {
	static int (*real)(int, unsigned long, void *);
	va_list args;
	va_start(args, request);
	void *arg = va_arg(args, void *);
	va_end(args);
	if (request == UDMABUF_CREATE) {
		struct udmabuf_create *asked = arg;
		if (asked->offset) {
			errno = EINVAL;
			return -1;
		}
		return fcntl(asked->memfd, F_DUPFD_CLOEXEC, 0);
	}
	if (!real) real = dlsym(RTLD_NEXT, "ioctl");
	int answer = real(file, request, arg);
	// memory with no device of its own is never out of step
	return answer < 0 && errno == ENOTTY && request == DMA_BUF_IOCTL_SYNC ? 0 : answer;
}
