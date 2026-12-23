/*
 * Takes UDP away from this process, for good: from then on, on every thread, the kernel answers EPERM to a request for an
 * internet socket that is not a TCP one. WebView's network code runs in this process, so no page can send anything around a
 * proxy with WebRTC, however it got hold of it. Used by Wall.kt. Built by scripts/build-wall.sh, without the NDK: no libc, no
 * headers, nothing but these system calls.
 */
typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;

#if defined(__aarch64__)
#define ARCH 0xC00000B7u
#define NR_prctl 167
#define NR_seccomp 277
#define NR_socket 198
static long call3(long n, long a, long b, long c) {
    register long x8 __asm__("x8") = n, x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = 0, x4 __asm__("x4") = 0;
    __asm__ volatile("svc 0" : "+r"(x0) : "r"(x8), "r"(x1), "r"(x2), "r"(x3), "r"(x4) : "memory", "cc");
    return x0;
}
#elif defined(__arm__)
#define ARCH 0x40000028u
#define NR_prctl 172
#define NR_seccomp 383
#define NR_socket 281
static long call3(long n, long a, long b, long c) {
    register long r7 __asm__("r7") = n, r0 __asm__("r0") = a, r1 __asm__("r1") = b, r2 __asm__("r2") = c;
    register long r3 __asm__("r3") = 0, r4 __asm__("r4") = 0;
    __asm__ volatile("svc 0" : "+r"(r0) : "r"(r7), "r"(r1), "r"(r2), "r"(r3), "r"(r4) : "memory", "cc");
    return r0;
}
#elif defined(__x86_64__)
#define ARCH 0xC000003Eu
#define NR_prctl 157
#define NR_seccomp 317
#define NR_socket 41
static long call3(long n, long a, long b, long c) {
    long ret;
    register long r10 __asm__("r10") = 0, r8 __asm__("r8") = 0;
    __asm__ volatile("syscall" : "=a"(ret) : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8) : "rcx", "r11", "memory", "cc");
    return ret;
}
#else
#error "no such phone"
#endif

struct op { u16 code; u8 yes, no; u32 k; };
struct prog { u16 len; const struct op *ops; };

#define LOAD(at) { 0x20, 0, 0, (at) }               /* BPF_LD | BPF_W | BPF_ABS */
#define AND(k) { 0x54, 0, 0, (k) }                  /* BPF_ALU | BPF_AND | BPF_K */
#define IS(k, yes, no) { 0x15, (yes), (no), (k) }   /* BPF_JMP | BPF_JEQ | BPF_K */
#define RET(k) { 0x06, 0, 0, (k) }                  /* BPF_RET | BPF_K */
#define ALLOW 0x7fff0000u
#define EPERM_ 0x00050001u                          /* SECCOMP_RET_ERRNO | EPERM */

/* struct seccomp_data: nr at 0, arch at 4, args (64 bits each, low half first) from 16 on. */
static const struct op ops[] = {
    LOAD(4), IS(ARCH, 0, 8),
    LOAD(0), IS(NR_socket, 0, 6),
    LOAD(16), IS(2 /* AF_INET */, 1, 0), IS(10 /* AF_INET6 */, 0, 3),
    LOAD(24), AND(0xf), IS(1 /* SOCK_STREAM */, 0, 1),
    RET(ALLOW),
    RET(EPERM_),
};

/* 0 when it is on, -errno when the kernel said no, or the id of a thread that could not be included. */
__attribute__((visibility("default"))) int Java_app_wisp_Wall_noUdp(void *env, void *type) {
    (void)env; (void)type;
    const struct prog p = { sizeof ops / sizeof ops[0], ops };
    long r = call3(NR_prctl, 38 /* PR_SET_NO_NEW_PRIVS */, 1, 0);
    if (r != 0) return (int)r;
    return (int)call3(NR_seccomp, 1 /* SECCOMP_SET_MODE_FILTER */, 1 /* SECCOMP_FILTER_FLAG_TSYNC */, (long)&p);
}
