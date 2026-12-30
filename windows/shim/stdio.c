/* What Microsoft's headers define inline and legacy_stdio_definitions.lib holds. */
typedef __builtin_va_list va_list;
__declspec(dllimport) void *__acrt_iob_func(unsigned);
__declspec(dllimport) int __stdio_common_vfprintf(unsigned long long, void *, const char *, void *, va_list);
__declspec(dllimport) int __stdio_common_vsprintf(unsigned long long, char *, unsigned long long, const char *, void *, va_list);
int printf(const char *f, ...) {
    va_list a; __builtin_va_start(a, f);
    int n = __stdio_common_vfprintf(0, __acrt_iob_func(1), f, 0, a);
    __builtin_va_end(a); return n;
}
int snprintf(char *out, unsigned long long size, const char *f, ...) {
    va_list a; __builtin_va_start(a, f);
    int n = __stdio_common_vsprintf(2 /* C99 snprintf */, out, size, f, 0, a);
    __builtin_va_end(a); return n < 0 ? -1 : n;
}
