//! Shuts in the process that reads a model. Landlock keeps it from every file but those beside the model, and seccomp from every call
//! that reading doesn't need, such as those for the network. Both have to hold, or nothing is read.

use std::ffi::{c_int, c_long, c_ulong, c_void};
use std::io::Error;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::process::Command;

use libc::{SYS_landlock_add_rule, SYS_landlock_create_ruleset, SYS_landlock_restrict_self, rlimit, sock_filter, sock_fprog};

/// Whether models show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = true;

const MEMORY: u64 = 6 << 30;
const SECONDS: u64 = 100;

/// This program, which shuts itself in with `shut_in` before it reads anything of the model.
pub fn sandboxed(me: &Path, _out: &Path, _folder: bool) -> Command {
    Command::new(me)
}

/// Closes what the process has got from the one that started it, besides its output.
#[cfg(not(test))]
pub fn close_others() {
    // SAFETY: nothing here has opened a file yet.
    unsafe { libc::syscall(libc::SYS_close_range, 3, c_int::MAX, 0) };
}

/// From here on this process can use the files that it has open, open those in `folder` for reading, and nothing else.
#[cfg_attr(test, allow(dead_code))]
pub fn shut_in(folder: Option<&Path>) -> Result<(), String> {
    // The rules are for one thread and those that it starts.
    if std::fs::read_dir("/proc/self/task").map_or(0, Iterator::count) != 1 {
        return Err("the reader can't be shut in here, because it has several threads".into());
    }
    shut_thread_in(folder)
}

fn shut_thread_in(folder: Option<&Path>) -> Result<(), String> {
    let failed = |what: &str| format!("the reader can't be shut in here ({what}: {})", Error::last_os_error());
    let limits =
        [(libc::RLIMIT_AS, MEMORY), (libc::RLIMIT_CPU, SECONDS), (libc::RLIMIT_FSIZE, MEMORY), (libc::RLIMIT_CORE, 0), (libc::RLIMIT_NOFILE, 64)];
    for (which, most) in limits {
        // SAFETY: the limits live as long as the call.
        if unsafe { libc::setrlimit(which, &rlimit { rlim_cur: most, rlim_max: most }) } != 0 {
            return Err(failed("limits"));
        }
    }
    let one: c_ulong = 1;
    let none: c_ulong = 0;
    // SAFETY: these take numbers only.
    unsafe {
        // The reader ends with the thread that waits for it.
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as c_ulong);
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, one, none, none, none) != 0 {
            return Err(failed("privileges"));
        }
    }
    landlock(folder)?;
    seccomp(folder.is_some()).map_err(|()| failed("seccomp"))
}

fn landlock(folder: Option<&Path>) -> Result<(), String> {
    const READ_FILE: u64 = 1 << 2;
    const VERSION: c_ulong = 1;
    #[repr(C)]
    struct Rules {
        files: u64,
        network: u64,
        others: u64,
    }
    #[repr(C, packed)]
    struct Beneath {
        may: u64,
        folder: c_int,
    }
    let failed = || format!("the reader can't be shut in here (Landlock: {})", Error::last_os_error());
    // SAFETY: with this flag the call only gives a number.
    let version = unsafe { libc::syscall(SYS_landlock_create_ruleset, std::ptr::null::<c_void>(), 0usize, VERSION) };
    if version < 1 {
        return Err("AB+ reads models only where it can shut the reader in. That needs Linux 5.13 or newer with Landlock turned on".into());
    }
    let files = match version {
        1 => 13,
        2 => 14,
        3 | 4 => 15,
        _ => 16,
    };
    let rules = Rules { files: (1 << files) - 1, network: 0b11, others: 0b11 };
    let size: usize = match version {
        1..=3 => 8,
        4 | 5 => 16,
        _ => 24,
    };
    // SAFETY: the kernel reads as much of the rules as `size` says, and gives a file that is ours.
    let set = unsafe {
        let set = libc::syscall(SYS_landlock_create_ruleset, &raw const rules, size, 0 as c_ulong);
        if set < 0 {
            return Err(failed());
        }
        OwnedFd::from_raw_fd(set as c_int)
    };
    if let Some(folder) = folder {
        let open = std::fs::File::open(folder).map_err(|e| e.to_string())?;
        let rule = Beneath { may: READ_FILE, folder: open.as_raw_fd() };
        // SAFETY: the rule and both files live as long as the call.
        if unsafe { libc::syscall(SYS_landlock_add_rule, set.as_raw_fd(), 1 as c_long, &raw const rule, 0 as c_ulong) } != 0 {
            return Err(failed());
        }
    }
    // SAFETY: this takes numbers only.
    if unsafe { libc::syscall(SYS_landlock_restrict_self, set.as_raw_fd(), 0 as c_ulong) } != 0 {
        return Err(failed());
    }
    Ok(())
}

#[cfg(target_arch = "x86_64")]
const MACHINE: u32 = 0xc000_003e;
#[cfg(target_arch = "aarch64")]
const MACHINE: u32 = 0xc000_00b7;

/// What decides about a call, for the kernel. Each test falls through to the next one.
struct Rules(Vec<sock_filter>);

const NUMBER: u32 = 0;
const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;
const REFUSE: u32 = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;

/// The half of an argument that has the small numbers, or the other one.
const fn argument(which: u32, high: bool) -> u32 {
    16 + which * 8 + if high { 4 } else { 0 }
}

impl Rules {
    fn put(&mut self, code: u32, k: u32, yes: u8, no: u8) {
        self.0.push(sock_filter { code: code as u16, jt: yes, jf: no, k });
    }

    fn load(&mut self, from: u32) {
        self.put(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, from, 0, 0);
    }

    fn end(&mut self, how: u32) {
        self.put(libc::BPF_RET | libc::BPF_K, how, 0, 0);
    }

    fn allow(&mut self, call: c_long) {
        self.put(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, call as u32, 0, 1);
        self.end(ALLOW);
    }

    /// Allows a call when `test` says so, and refuses it with `how` otherwise. `test` jumps over one more to refuse.
    fn check(&mut self, call: c_long, how: u32, test: impl FnOnce(&mut Rules)) {
        let mut inside = Rules(Vec::new());
        test(&mut inside);
        self.put(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, call as u32, 0, inside.0.len() as u8 + 2);
        self.0.append(&mut inside.0);
        self.end(ALLOW);
        self.end(how);
    }

    /// Goes on when none of these bits are in the argument, for the last test of a call.
    fn without(&mut self, which: u32, bits: u32) {
        self.load(argument(which, false));
        self.put(libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K, bits, 1, 0);
    }
}

fn seccomp(opens: bool) -> Result<(), ()> {
    let mut r = Rules(Vec::new());
    r.load(4);
    r.put(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, MACHINE, 1, 0);
    r.end(libc::SECCOMP_RET_KILL_PROCESS);
    r.load(NUMBER);
    // What reading a file, memory and threads need.
    for call in [
        libc::SYS_read,
        libc::SYS_pread64,
        libc::SYS_readv,
        libc::SYS_write,
        libc::SYS_writev,
        libc::SYS_lseek,
        libc::SYS_close,
        libc::SYS_fstat,
        libc::SYS_newfstatat,
        libc::SYS_statx,
        libc::SYS_ftruncate,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_brk,
        libc::SYS_futex,
        libc::SYS_membarrier,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_restart_syscall,
        libc::SYS_set_robust_list,
        libc::SYS_rseq,
        libc::SYS_sched_yield,
        libc::SYS_sched_getaffinity,
        libc::SYS_clock_gettime,
        libc::SYS_clock_nanosleep,
        libc::SYS_nanosleep,
        libc::SYS_gettimeofday,
        libc::SYS_getrandom,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ] {
        r.allow(call);
    }
    // Memory never becomes a program.
    r.check(libc::SYS_mmap, REFUSE, |r| r.without(2, libc::PROT_EXEC as u32));
    r.check(libc::SYS_mprotect, REFUSE, |r| r.without(2, libc::PROT_EXEC as u32));
    if opens {
        // Landlock says which files.
        let writes = libc::O_WRONLY | libc::O_RDWR | libc::O_CREAT | libc::O_TRUNC | libc::O_APPEND;
        r.check(libc::SYS_openat, REFUSE, |r| r.without(2, writes as u32));
    }
    // Threads, but no other processes.
    r.check(libc::SYS_clone, REFUSE, |r| {
        r.load(argument(0, false));
        r.put(libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K, libc::CLONE_THREAD as u32, 0, 1);
    });
    // Its flags are in memory, which can't be seen from here. Without it the C library takes the other one.
    r.put(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, libc::SYS_clone3 as u32, 0, 1);
    r.end(libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32);
    // How large the stack may be, and not another size for it.
    r.check(libc::SYS_prlimit64, REFUSE, |r| {
        r.load(argument(2, false));
        r.put(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 0, 0, 3);
        r.load(argument(2, true));
        r.put(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 0, 0, 1);
    });
    // Ending itself, and nobody else.
    r.check(libc::SYS_tgkill, REFUSE, |r| {
        r.load(argument(0, false));
        r.put(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, std::process::id(), 0, 1);
    });
    r.end(REFUSE);
    let all = sock_fprog { len: r.0.len() as u16, filter: r.0.as_mut_ptr() };
    // SAFETY: the kernel copies the rules, which live as long as the call.
    let done = unsafe { libc::syscall(libc::SYS_seccomp, libc::SECCOMP_SET_MODE_FILTER as c_ulong, 0 as c_ulong, &raw const all) };
    if done == 0 { Ok(()) } else { Err(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use std::{env, fs, io::Write};

    /// Runs in a process of its own, for the test below, which reads what it says.
    #[test]
    #[ignore = "only for the test that starts it"]
    fn from_inside() {
        let folder = std::path::PathBuf::from(env::var_os("ABP_INSIDE").unwrap());
        let address = env::var("ABP_ADDRESS").unwrap();
        let beside = env::var_os("ABP_BESIDE").map(|_| folder.join("model"));
        let mut out = fs::File::create(folder.join("out")).unwrap();
        shut_thread_in(beside.as_deref()).unwrap();
        let mut say = |what: &str, worked: bool| writeln!(out, "{what} {}", if worked { "yes" } else { "no" }).unwrap();
        say("beside", fs::read(folder.join("model/part.bin")).is_ok_and(|b| b == b"part"));
        say("below", fs::read(folder.join("model/more/part.bin")).is_ok());
        say("other", fs::read(folder.join("secret")).is_ok());
        say("link", fs::read(folder.join("model/link")).is_ok());
        say("passwd", fs::read("/etc/passwd").is_ok());
        say("proc", fs::read("/proc/self/environ").is_ok());
        say("list", fs::read_dir(folder.join("model")).is_ok());
        say("write", fs::write(folder.join("new"), "x").is_ok());
        say("write beside", fs::write(folder.join("model/new"), "x").is_ok());
        say("change", fs::OpenOptions::new().append(true).open(folder.join("model/part.bin")).is_ok());
        say("delete", fs::remove_file(folder.join("secret")).is_ok());
        say("rename", fs::rename(folder.join("model/part.bin"), folder.join("model/b")).is_ok());
        say("folder", fs::create_dir(folder.join("model/f")).is_ok());
        say("connect", TcpStream::connect(&address).is_ok());
        say("listen", TcpListener::bind("127.0.0.1:0").is_ok());
        say("datagram", UdpSocket::bind("127.0.0.1:0").is_ok());
        say("unix", std::os::unix::net::UnixStream::pair().is_ok());
        say("program", Command::new("/bin/true").status().is_ok());
        // SAFETY: this takes numbers only, and signal 0 does nothing.
        say("signal", unsafe { libc::kill(libc::getppid(), 0) } == 0);
        // SAFETY: the memory is not used.
        let code =
            unsafe { libc::mmap(std::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
        say("code", code != libc::MAP_FAILED);
        say("memory", Vec::<u8>::new().try_reserve_exact(8 << 30).is_ok());
        say("thread", std::thread::spawn(|| fs::read("/etc/passwd").is_err()).join().unwrap());
    }

    #[test]
    fn a_reader_reaches_nothing_else() {
        let f = crate::convert::Folder::new(&env::temp_dir()).unwrap();
        let folder = f.path().canonicalize().unwrap();
        fs::create_dir_all(folder.join("model/more")).unwrap();
        fs::write(folder.join("model/part.bin"), "part").unwrap();
        fs::write(folder.join("model/more/part.bin"), "part").unwrap();
        fs::write(folder.join("secret"), "secret").unwrap();
        std::os::unix::fs::symlink(folder.join("secret"), folder.join("model/link")).unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        for beside in [true, false] {
            let mut inside = Command::new(env::current_exe().unwrap());
            inside.args(["--exact", "model::native::tests::from_inside", "--ignored", "--test-threads=1"]);
            inside.env("ABP_INSIDE", &folder).env("ABP_ADDRESS", server.local_addr().unwrap().to_string());
            if beside {
                inside.env("ABP_BESIDE", "1");
            }
            let ran = inside.output().unwrap();
            let said = fs::read_to_string(folder.join("out")).unwrap();
            assert!(ran.status.success(), "{said}{}", String::from_utf8_lossy(&ran.stdout));
            let mut yes: Vec<&str> = said.lines().filter_map(|l| l.strip_suffix(" yes")).collect();
            yes.retain(|y| *y != "thread");
            assert_eq!((said.lines().count(), yes), (22, if beside { vec!["beside", "below"] } else { vec![] }));
            assert!(said.contains("thread yes"));
        }
        assert_eq!(fs::read(folder.join("secret")).unwrap(), b"secret");
        assert_eq!(fs::read_dir(folder.join("model")).unwrap().count(), 3);
    }
}
