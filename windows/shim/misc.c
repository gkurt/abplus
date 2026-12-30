int _fltused = 0x9875;
/* The table of C++'s type_info, which Rust's panic points at. Nothing calls through it. */
void *type_info_vtable[2] __asm__("??_7type_info@@6B@") = { 0, 0 };
