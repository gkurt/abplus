/* Thread-local storage directory. The loader reads it; lld-link finds it by the name _tls_used.
   Rust's std puts its thread callbacks in .CRT$XLB, between the two ends below. */
#pragma section(".tls", read, write)
#pragma section(".tls$ZZZ", read, write)
#pragma section(".CRT$XLA", read)
#pragma section(".CRT$XLZ", read)
typedef void (*callback)(void *, unsigned long, void *);
unsigned long _tls_index = 0;
__declspec(allocate(".tls")) char *_tls_start = 0;
__declspec(allocate(".tls$ZZZ")) char *_tls_end = 0;
__declspec(allocate(".CRT$XLA")) const callback __xl_a = 0;
__declspec(allocate(".CRT$XLZ")) const callback __xl_z = 0;
struct tls_directory { void *start, *end, *index, *callbacks; unsigned long zero, flags; };
const struct tls_directory _tls_used = { &_tls_start, &_tls_end, &_tls_index, (void *)(&__xl_a + 1), 0, 0 };
