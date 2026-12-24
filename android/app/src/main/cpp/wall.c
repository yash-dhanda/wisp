/*
 * The two things Wall.kt takes away from WebView, whose network code runs in this process:
 *  - UDP, for good (noUdp): from then on, on every thread, the kernel answers EPERM to a request for an internet socket that is
 *    not a TCP one. So no page can send anything around a proxy with WebRTC, however it got hold of it.
 *  - Name lookups, while a switch is on (findLookups, shutLookups): a page can ask for one with <link rel=dns-prefetch> or a
 *    header, and WebView then asks the phone's own DNS, proxy or not. With every connection going to wisp on 127.0.0.1 it never
 *    needs an answer. Its library calls getaddrinfo through a table of addresses that the linker filled in; the entry is
 *    replaced with a function here. The rest of the app, Java included, looks names up as before.
 * Built by scripts/build-wall.sh, without the NDK: no headers and no libc, only system calls and three functions of the linker.
 */
typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;

#if defined(__aarch64__)
#define ARCH 0xC00000B7u
#define NR_prctl 167
#define NR_mprotect 226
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
#define NR_mprotect 125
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
#define NR_mprotect 10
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

/* ---- name lookups ---- */

typedef unsigned long uptr;
typedef unsigned long long u64;

#if defined(__LP64__)
struct phdr { u32 type, flags; uptr off, vaddr, paddr, filesz, memsz, align; };
#else
struct phdr { u32 type; uptr off, vaddr, paddr, filesz, memsz; u32 flags; uptr align; };
#endif
struct lib { uptr base; const char *name; const struct phdr *ph; u16 n; }; /* the start of struct dl_phdr_info */
struct hints { int flags; };                                               /* the start of struct addrinfo */

#define FROM_LINKER __attribute__((visibility("default"))) extern
FROM_LINKER void *dlopen(const char *file, int flags);
FROM_LINKER void *dlsym(void *lib, const char *name);
FROM_LINKER int dl_iterate_phdr(int (*each)(struct lib *, uptr, void *), void *data);

static volatile int shut, refused;

typedef int lookup(const char *, const char *, const struct hints *, void **);
typedef int lookup_on(u64, const char *, const char *, const struct hints *, void **);
typedef int query(u64, const char *, int, int, u32);
typedef int packet(u64, const u8 *, uptr, u32);
static lookup *real_lookup;
static lookup_on *real_lookup_on;
static query *real_query;
static packet *real_packet;

static int no(void) { refused++; return 1; }

/* "No such name" for a name; an address written out (AI_NUMERICHOST), or none at all, asks nobody and stays allowed. */
static int refuses(const char *name, const struct hints *h) { return shut && name && !(h && (h->flags & 4)) && no(); }

static int my_lookup(const char *name, const char *service, const struct hints *h, void **out) {
    return refuses(name, h) ? 8 /* EAI_NONAME */ : real_lookup(name, service, h, out);
}
static int my_lookup_on(u64 net, const char *name, const char *service, const struct hints *h, void **out) {
    return refuses(name, h) ? 8 : real_lookup_on(net, name, service, h, out);
}
static int my_query(u64 net, const char *name, int class, int type, u32 flags) {
    return shut && no() ? -111 /* ECONNREFUSED */ : real_query(net, name, class, type, flags);
}
static int my_packet(u64 net, const u8 *msg, uptr size, u32 flags) {
    return shut && no() ? -111 : real_packet(net, msg, size, flags);
}

static struct { const char *lib, *name; void **real; void *mine; } const calls[] = {
    { "libc.so", "getaddrinfo", (void **)&real_lookup, (void *)my_lookup }, /* must be first: the one that has to be found */
    { "libandroid.so", "android_getaddrinfofornetwork", (void **)&real_lookup_on, (void *)my_lookup_on },
    { "libandroid.so", "android_res_nquery", (void **)&real_query, (void *)my_query },
    { "libandroid.so", "android_res_nsend", (void **)&real_packet, (void *)my_packet },
};
#define CALLS (sizeof calls / sizeof calls[0])

struct search { uptr page; int found, error; };

static int has(const char *text, const char *word) {
    for (; *text; text++) {
        int i = 0;
        while (word[i] && text[i] == word[i]) i++;
        if (!word[i]) return 1;
    }
    return 0;
}

static void swap(struct search *s, uptr from, uptr to, int locked) {
    for (uptr at = (from + sizeof(uptr) - 1) & ~(sizeof(uptr) - 1); at + sizeof(uptr) <= to; at += sizeof(uptr))
        for (uptr c = 0; c < CALLS; c++) {
            void *volatile *slot = (void *volatile *)at;
            if (!*calls[c].real || *slot != *calls[c].real) continue;
            uptr page = at & ~(s->page - 1);
            long r = locked ? call3(NR_mprotect, (long)page, (long)s->page, 3 /* read, write */) : 0;
            if (r != 0) { s->error = (int)r; continue; }
            *slot = calls[c].mine;
            if (locked) call3(NR_mprotect, (long)page, (long)s->page, 1 /* read */);
            if (c == 0) s->found++;
        }
}

/* WebView's library is libwebviewchromium.so, or libmonochrome.so (or _64) inside another app's file: its name or path says so. */
static int look(struct lib *l, uptr size, void *data) {
    struct search *s = data;
    (void)size;
    if (!l->name || !(has(l->name, "webview") || has(l->name, "chrom"))) return 0;
    uptr from = 0, to = 0; /* what the linker made read-only again after filling it in: the table is in there */
    for (u16 i = 0; i < l->n; i++) if (l->ph[i].type == 0x6474e552 /* PT_GNU_RELRO */) {
        from = l->base + l->ph[i].vaddr; to = from + l->ph[i].memsz;
        swap(s, from, to, 1);
    }
    for (u16 i = 0; i < l->n; i++) if (l->ph[i].type == 1 /* PT_LOAD */ && (l->ph[i].flags & 2 /* writable */)) {
        uptr a = l->base + l->ph[i].vaddr, b = a + l->ph[i].filesz;
        if (from < b && to > a) { swap(s, a, from > a ? from : a, 0); swap(s, to < b ? to : b, b, 0); } else swap(s, a, b, 0);
    }
    return 0;
}

/*
 * Put this file's functions in the place of the real ones in WebView's library, which must be loaded. They pass every call on
 * until shutLookups. How many places getaddrinfo was found in (0: this WebView is not built as expected), or -errno.
 */
__attribute__((visibility("default"))) int Java_app_wisp_Wall_findLookups(void *env, void *type, int page) {
    (void)env; (void)type;
    for (uptr c = 0; c < CALLS; c++) {
        if (*calls[c].real) continue;
        void *lib = dlopen(calls[c].lib, 1 /* RTLD_LAZY */);
        if (lib) *calls[c].real = dlsym(lib, calls[c].name);
    }
    if (!real_lookup) return 0;
    struct search s = { (uptr)page, 0, 0 };
    dl_iterate_phdr(look, &s);
    return s.found ? s.found : s.error;
}

__attribute__((visibility("default"))) void Java_app_wisp_Wall_shutLookups(void *env, void *type, unsigned char on) {
    (void)env; (void)type;
    shut = on;
}

/* How many lookups were refused since wisp started. */
__attribute__((visibility("default"))) int Java_app_wisp_Wall_refusedLookups(void *env, void *type) {
    (void)env; (void)type;
    return refused;
}
