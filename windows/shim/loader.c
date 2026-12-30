/* What WebView2's loader takes from Microsoft's C++ runtime: memory, statics that are made once, and guards. */
typedef unsigned __int64 size;
void *malloc(size);
void free(void *);

const char nothrow __asm__("?nothrow@std@@3Unothrow_t@1@B") = 0;
void *new_nothrow(size n, const void *how) __asm__("??2@YAPEAX_KAEBUnothrow_t@std@@@Z");
void *new_nothrow(size n, const void *how) { return malloc(n ? n : 1); }
void *new_array(size n) __asm__("??_U@YAPEAX_K@Z");
void *new_array(size n) { return malloc(n ? n : 1); }
void delete_sized(void *p, size n) __asm__("??3@YAXPEAX_K@Z");
void delete_sized(void *p, size n) { free(p); }
void delete_array(void *p) __asm__("??_V@YAXPEAX@Z");
void delete_array(void *p) { free(p); }

/* As the C++ ABI of Microsoft has it: 0 before, -1 while, and a count after. */
#define NEVER ((int)0x80000000)
__declspec(thread) int _Init_thread_epoch = NEVER;
static int epoch = NEVER;
static void *lock, *ended;
__declspec(dllimport) void __stdcall AcquireSRWLockExclusive(void **);
__declspec(dllimport) void __stdcall ReleaseSRWLockExclusive(void **);
__declspec(dllimport) int __stdcall SleepConditionVariableSRW(void **, void **, unsigned long, unsigned long);
__declspec(dllimport) void __stdcall WakeAllConditionVariable(void **);
void _Init_thread_header(int *state) {
    AcquireSRWLockExclusive(&lock);
    while (*state == -1) SleepConditionVariableSRW(&ended, &lock, 0xffffffff, 0);
    if (!*state) *state = -1;
    else _Init_thread_epoch = epoch;
    ReleaseSRWLockExclusive(&lock);
}
void _Init_thread_footer(int *state) {
    AcquireSRWLockExclusive(&lock);
    *state = ++epoch;
    _Init_thread_epoch = epoch;
    ReleaseSRWLockExclusive(&lock);
    WakeAllConditionVariable(&ended);
}

/* Set anew by nothing, so it finds accidents and not attacks. */
size __security_cookie = 0x2b992ddfa232;
/* Calls through pointers are not checked, as in the rest of the program. */
void guard_call(void);
#ifdef _M_X64
void (*__guard_dispatch_icall_fptr)(void) = guard_call;
#else
void (*__guard_check_icall_fptr)(void) = guard_call;
#endif
