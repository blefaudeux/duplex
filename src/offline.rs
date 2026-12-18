//! Install a process-wide network restriction before starting any children.
use anyhow::{Result, ensure};
use libc::{c_int, c_uint, c_void};

#[link(name = "libseccomp.so.2", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn seccomp_init(action: c_uint) -> *mut c_void;
    fn seccomp_rule_add_array(
        ctx: *mut c_void,
        action: c_uint,
        syscall: c_int,
        count: c_uint,
        rules: *const Comparison,
    ) -> c_int;
    fn seccomp_load(ctx: *mut c_void) -> c_int;
    fn seccomp_release(ctx: *mut c_void);
}

#[repr(C)]
struct Comparison {
    arg: c_uint,
    op: c_uint,
    a: u64,
    b: u64,
}

pub fn restrict() -> Result<()> {
    const ALLOW: u32 = 0x7fff0000;
    const ERRNO: u32 = 0x50000;
    const NE: u32 = 1;
    let rule = Comparison {
        arg: 0,
        op: NE,
        a: libc::AF_UNIX as u64,
        b: 0,
    };
    // SAFETY: single-threaded startup. The rule has the libseccomp scmp_arg_cmp
    // ABI. Keep it alive until libseccomp has copied it, then release the context.
    unsafe {
        let ctx = seccomp_init(ALLOW);
        ensure!(!ctx.is_null(), "seccomp initialization failed");
        let ok = seccomp_rule_add_array(
            ctx,
            ERRNO | libc::EACCES as u32,
            libc::SYS_socket as i32,
            1,
            &rule,
        ) == 0
            && seccomp_load(ctx) == 0;
        seccomp_release(ctx);
        ensure!(ok, "could not enforce offline mode");
        libc::umask(0o077);
        libc::nice(7);
        let limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        ensure!(
            libc::setrlimit(libc::RLIMIT_CORE, &limit) == 0,
            "could not disable core dumps"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn filter_is_inherited() {
        // Use a separate test process so other test threads are unaffected.
        if std::env::var_os("DUPLEX_TEST_NETWORK").is_some() {
            super::restrict().unwrap();
            std::os::unix::net::UnixStream::pair().unwrap();
            for addr in ["127.0.0.1:0", "[::1]:0"] {
                assert_eq!(
                    std::net::UdpSocket::bind(addr).unwrap_err().raw_os_error(),
                    Some(libc::EACCES)
                );
            }
            assert!(std::process::Command::new("/usr/bin/python3")
                .args(["-c", "import socket\ntry: socket.socket()\nexcept PermissionError: exit(0)\nexit(1)"])
                .status().unwrap().success());
        } else {
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "offline::tests::filter_is_inherited"])
                    .env("DUPLEX_TEST_NETWORK", "1")
                    .status()
                    .unwrap()
                    .success()
            );
        }
    }
}
