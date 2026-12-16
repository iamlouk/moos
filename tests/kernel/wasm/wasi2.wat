;; WASI preview 2 in-kernel test: one guest exercising the wasip2 surface
;; (wasi:cli stdio/args/exit, wasi:clocks, wasi:random, wasi:filesystem
;; path-open + fd-read/write/seek/close over the moosk VFS/9p, then the
;; rest of the p2 fs surface — mkdir, a second preopen (path-open DIRECTORY),
;; create/write via that dirfd, fd/path-filestat-get, fd-readdir on the
;; dirfd and the 9p root, rename, EXCL, TRUNC, fd-filestat-set-size (grow,
;; shrink and the ENOSYS/EISDIR/EBADF error legs), unlink/rmdir — over tmpfs
;; (/tmp) in sequence. Run with two extra args so args-sizes-get reports
;; argc=3 ("aa"/"bbb").
;;
;; The .wat IS the lit test: the RUN lines below build this file with
;; wat2wasm and run it through the kernel `run-wasm` command on all
;; three arches; FileCheck checks the guest output against the CHECK
;; lines. %S is this directory; the 9p share fixture is shared with
;; the other kernel tests (fixture/hello.txt = "moosk 9p works\n").
;; RUN: rm -rf %t.fs && cp -R %S/../../fixture %t.fs && wat2wasm %s -o %t.fs/wasi2.wasm
;; RUN: printf 'run-wasm /wasi2.wasm aa bbb\nbye\n' | %{qemu-arm64} -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
;; CHECK-DAG: p2-stdio-ok
;; CHECK-DAG: p2-args-ok
;; CHECK-DAG: p2-clock-ok
;; CHECK-DAG: p2-rand-ok
;; CHECK-DAG: moosk 9p works
;; CHECK-DAG: rks
;; CHECK-DAG: p2-noent-ok
;; CHECK-DAG: p2-mkdir-ok
;; CHECK-DAG: p2-dirfd-ok
;; CHECK-DAG: p2-fstat-ok
;; CHECK-DAG: p2-rddir-ok
;; CHECK-DAG: p2-rdroot-ok
;; CHECK-DAG: p2-rename-ok
;; CHECK-DAG: p2-excl-ok
;; CHECK-DAG: p2-trunc-ok
;; CHECK-DAG: p2-set-size-ok
;; CHECK-DAG: p2-set-size-errno-ok
;; CHECK-DAG: p2-unlink-ok
;; CHECK-DAG: p2-rmdir-ok
;; CHECK-DAG: run-wasm: exited (42)
;; CHECK: moosk: bye
(module
  (import "wasi:cli/stdio@0.2.0" "stdout" (func $stdout (result i32)))
  (import "wasi:cli/args@0.2.0" "args-sizes-get" (func $asz (param i32 i32) (result i32)))
  (import "wasi:cli/args@0.2.0" "args-get" (func $agt (param i32 i32) (result i32)))
  (import "wasi:clocks/wall-clock@0.2.0" "now" (func $wallnow (result i64)))
  (import "wasi:random/random@0.2.0" "get-random-bytes" (func $rndb (param i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-close" (func $fd_close (param i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "path-open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-readdir" (func $fd_rddir (param i32 i32 i32 i64 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-filestat-get" (func $fd_fstat (param i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-filestat-set-size" (func $fd_set_size (param i32 i64) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "path-filestat-get" (func $p_fstat (param i32 i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "path-create-directory" (func $p_mkdir (param i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "path-unlink-file" (func $p_unlink (param i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "path-remove-directory" (func $p_rmdir (param i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "path-rename" (func $p_rename (param i32 i32 i32 i32 i32 i32) (result i32)))
  (import "wasi:cli/exit@0.2.0" "exit" (func $exit (param i32)))
  (memory (export "memory") 1)
  ;; iovec for $emit at 0, for file reads/writes at 8; scratch at 500+
  (data (i32.const 256) "p2-stdio-ok\n")
  (data (i32.const 280) "p2-args-ok\n")
  (data (i32.const 300) "p2-clock-ok\n")
  (data (i32.const 320) "p2-rand-ok\n")
  (data (i32.const 340) "p2-noent-ok\n")
  (data (i32.const 360) "hello.txt")
  (data (i32.const 380) "nope.txt")
  ;; tmpfs paths + write data: "/tmp/p2d" 700, "f.txt" 708, "/tmp/p2a.txt" 716,
  ;; "/tmp/p2b.txt" 728, "/tmp/p2d/f.txt" 740, "xy" 756
  (data (i32.const 700) "/tmp/p2d")
  (data (i32.const 708) "f.txt")
  (data (i32.const 716) "/tmp/p2a.txt")
  (data (i32.const 728) "/tmp/p2b.txt")
  (data (i32.const 740) "/tmp/p2d/f.txt")
  (data (i32.const 756) "xy")
  ;; status strings for the fs section (880+, clear of the args scratch)
  (data (i32.const 880) "p2-mkdir-ok\n")
  (data (i32.const 892) "p2-dirfd-ok\n")
  (data (i32.const 904) "p2-fstat-ok\n")
  (data (i32.const 916) "p2-rddir-ok\n")
  (data (i32.const 928) "p2-rdroot-ok\n")
  (data (i32.const 944) "p2-rename-ok\n")
  (data (i32.const 956) "p2-excl-ok\n")
  (data (i32.const 968) "p2-trunc-ok\n")
  (data (i32.const 980) "p2-unlink-ok\n")
  (data (i32.const 992) "p2-rmdir-ok\n")
  (data (i32.const 1600) "p2-set-size-ok\n")
  (data (i32.const 1620) "p2-set-size-errno-ok\n")
  ;; write (ptr,len) to stdout; nwritten out at 504
  (func $emit (param $ptr i32) (param $len i32)
    (i32.store (i32.const 0) (local.get $ptr))
    (i32.store (i32.const 4) (local.get $len))
    (drop (call $fd_write (call $stdout) (i32.const 0) (i32.const 1) (i32.const 504))))
  ;; exit(code) when !ok
  (func $check (param $ok i32) (param $code i32)
    (if (i32.eqz (local.get $ok)) (then (call $exit (local.get $code)))))
  (func (export "_start") (local $p i32)
    ;; stdio: emit via the stdout() getter
    (call $emit (i32.const 256) (i32.const 12))
    ;; args: argc must be 3 (module path + "aa" + "bbb"), argv[1] = "aa"
    (drop (call $asz (i32.const 508) (i32.const 512)))
    (call $check (i32.eq (i32.load (i32.const 508)) (i32.const 3)) (i32.const 2))
    (drop (call $agt (i32.const 520) (i32.const 536)))
    (local.set $p (i32.load (i32.const 524)))
    (call $check
      (i32.and (i32.eq (i32.load8_u (local.get $p)) (i32.const 0x61))
               (i32.eq (i32.load8_u (i32.add (local.get $p) (i32.const 1))) (i32.const 0x61)))
      (i32.const 3))
    (call $emit (i32.const 280) (i32.const 11))
    ;; clock: wall-clock now() must be nonzero
    (call $check (i64.ne (call $wallnow) (i64.const 0)) (i32.const 4))
    (call $emit (i32.const 300) (i32.const 12))
    ;; random: get-random-bytes(400, 8) -> SUCCESS
    (call $check (i32.eq (call $rndb (i32.const 400) (i32.const 8)) (i32.const 0)) (i32.const 5))
    (call $emit (i32.const 320) (i32.const 11))
    ;; filesystem: path-open("hello.txt") via preopen fd 3, rights=FD_READ
    (call $check
      (i32.eq (call $path_open (i32.const 3) (i32.const 0) (i32.const 360) (i32.const 9)
                 (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 500))
              (i32.const 0))
      (i32.const 6))
    ;; fd-read 15 bytes (whole "moosk 9p works\n"), then write them to stdout
    (i32.store (i32.const 8) (i32.const 2048))
    (i32.store (i32.const 12) (i32.const 15))
    (call $check (i32.eq (call $fd_read (i32.load (i32.const 500)) (i32.const 8) (i32.const 1) (i32.const 504))
                        (i32.const 0))
                 (i32.const 7))
    (call $check (i32.eq (i32.load (i32.const 504)) (i32.const 15)) (i32.const 8))
    (call $emit (i32.const 2048) (i32.const 15))
    ;; fd-seek END -4 -> offset 11, read 4 more ("rks\n"), write out
    (call $check (i32.eq (call $fd_seek (i32.load (i32.const 500)) (i64.const -4) (i32.const 2) (i32.const 560))
                        (i32.const 0))
                 (i32.const 9))
    (call $check (i64.eq (i64.load (i32.const 560)) (i64.const 11)) (i32.const 10))
    (i32.store (i32.const 12) (i32.const 4))
    (call $check (i32.eq (call $fd_read (i32.load (i32.const 500)) (i32.const 8) (i32.const 1) (i32.const 504))
                        (i32.const 0))
                 (i32.const 11))
    (call $emit (i32.const 2048) (i32.const 4))
    (call $check (i32.eq (call $fd_close (i32.load (i32.const 500))) (i32.const 0)) (i32.const 12))
    ;; path-open("nope.txt") -> ENOENT (44)
    (call $check
      (i32.eq (call $path_open (i32.const 3) (i32.const 0) (i32.const 380) (i32.const 8)
                 (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 500))
              (i32.const 44))
      (i32.const 13))
    (call $emit (i32.const 340) (i32.const 12))
    ;; ---- rest of the p2 fs surface over tmpfs (/tmp) ----
    ;; scratch slots: 600 = dirfd, 604 = file fd, 608 = nwritten, 612 = rd used,
    ;; 620 = scratch fd, 800 = filestat (64 B); readdir buf at 1024
    ;; mkdir /tmp/p2d -> 0, again -> EEXIST (20)
    (call $check (i32.eq (call $p_mkdir (i32.const 3) (i32.const 700) (i32.const 8)) (i32.const 0)) (i32.const 20))
    (call $check (i32.eq (call $p_mkdir (i32.const 3) (i32.const 700) (i32.const 8)) (i32.const 20)) (i32.const 21))
    (call $emit (i32.const 880) (i32.const 12))
    ;; path-open("/tmp/p2d", DIRECTORY) -> a second preopen (dirfd at 600)
    (call $check
      (i32.eq (call $path_open (i32.const 3) (i32.const 0) (i32.const 700) (i32.const 8)
                 (i32.const 2) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 600))
              (i32.const 0))
      (i32.const 22))
    (call $emit (i32.const 892) (i32.const 12))
    ;; create "f.txt" via the new dirfd (CREAT, rights FD_READ|FD_WRITE = 66)
    (call $check
      (i32.eq (call $path_open (i32.load (i32.const 600)) (i32.const 0) (i32.const 708) (i32.const 5)
                 (i32.const 1) (i64.const 66) (i64.const 0) (i32.const 0) (i32.const 604))
              (i32.const 0))
      (i32.const 23))
    ;; write "xy" (iov {456, 2} at 8)
    (i32.store (i32.const 8) (i32.const 756))
    (i32.store (i32.const 12) (i32.const 2))
    (call $check (i32.eq (call $fd_write (i32.load (i32.const 604)) (i32.const 8) (i32.const 1) (i32.const 608))
                        (i32.const 0))
                 (i32.const 24))
    ;; fd-filestat-get(filefd, 616): type regular (7) at 632, size 2 at 648
    (call $check (i32.eq (call $fd_fstat (i32.load (i32.const 604)) (i32.const 800)) (i32.const 0)) (i32.const 25))
    (call $check (i32.and (i32.eq (i32.load8_u (i32.const 816)) (i32.const 7))
                         (i64.eq (i64.load (i32.const 832)) (i64.const 2)))
                 (i32.const 26))
    ;; path-filestat-get("/tmp/p2d/f.txt", 616): size 2
    (call $check (i32.eq (call $p_fstat (i32.const 3) (i32.const 0) (i32.const 740) (i32.const 14) (i32.const 800))
                        (i32.const 0))
                 (i32.const 53))
    (call $check (i64.eq (i64.load (i32.const 832)) (i64.const 2)) (i32.const 54))
    (call $emit (i32.const 904) (i32.const 11))
    ;; fd-readdir(dirfd, 1024, 512, 0, 612): one entry "f.txt" = 24+5 = 29 used,
    ;; d_type 7 at 1032, d_namlen 5 at 1040, name "f.tx" at 1048
    (call $check (i32.eq (call $fd_rddir (i32.load (i32.const 600)) (i32.const 1024) (i32.const 512)
                                          (i64.const 0) (i32.const 612))
                        (i32.const 0))
                 (i32.const 27))
    (call $check (i32.and (i32.eq (i32.load (i32.const 612)) (i32.const 29))
                         (i32.eq (i32.load8_u (i32.const 1032)) (i32.const 7)))
                 (i32.const 28))
    (call $check (i32.and (i64.eq (i64.load (i32.const 1040)) (i64.const 5))
                         (i32.eq (i32.load (i32.const 1048)) (i32.const 2020879974))) ;; "f.tx"
                 (i32.const 29))
    (call $emit (i32.const 916) (i32.const 12))
    ;; fd-readdir on the preopen fd 3 (9p root): errno 0, something listed
    (call $check (i32.eq (call $fd_rddir (i32.const 3) (i32.const 1024) (i32.const 512)
                                          (i64.const 0) (i32.const 612))
                        (i32.const 0))
                 (i32.const 30))
    (call $check (i32.gt_u (i32.load (i32.const 612)) (i32.const 0)) (i32.const 31))
    (call $emit (i32.const 928) (i32.const 13))
    ;; create /tmp/p2a.txt, write "xy", close
    (call $check
      (i32.eq (call $path_open (i32.const 3) (i32.const 0) (i32.const 716) (i32.const 11)
                 (i32.const 1) (i64.const 66) (i64.const 0) (i32.const 0) (i32.const 620))
              (i32.const 0))
      (i32.const 34))
    (call $check (i32.eq (call $fd_write (i32.load (i32.const 620)) (i32.const 8) (i32.const 1) (i32.const 608))
                        (i32.const 0))
                 (i32.const 35))
    (call $check (i32.eq (call $fd_close (i32.load (i32.const 620))) (i32.const 0)) (i32.const 36))
    ;; rename /tmp/p2a.txt -> /tmp/p2b.txt: b has size 2, a is gone (ENOENT 44)
    (call $check (i32.eq (call $p_rename (i32.const 3) (i32.const 716) (i32.const 11)
                                           (i32.const 3) (i32.const 728) (i32.const 11))
                        (i32.const 0))
                 (i32.const 37))
    (call $check (i32.eq (call $p_fstat (i32.const 3) (i32.const 0) (i32.const 728) (i32.const 11) (i32.const 800))
                        (i32.const 0))
                 (i32.const 38))
    (call $check (i64.eq (i64.load (i32.const 832)) (i64.const 2)) (i32.const 39))
    (call $check (i32.eq (call $p_fstat (i32.const 3) (i32.const 0) (i32.const 716) (i32.const 11) (i32.const 800))
                        (i32.const 44))
                 (i32.const 40))
    (call $emit (i32.const 944) (i32.const 12))
    ;; CREAT|EXCL on the existing /tmp/p2b.txt -> EEXIST (20)
    (call $check
      (i32.eq (call $path_open (i32.const 3) (i32.const 0) (i32.const 728) (i32.const 11)
                 (i32.const 5) (i64.const 66) (i64.const 0) (i32.const 0) (i32.const 620))
              (i32.const 20))
      (i32.const 41))
    (call $emit (i32.const 956) (i32.const 11))
    ;; TRUNC (no CREAT) on /tmp/p2b.txt -> opens with size 0
    (call $check
      (i32.eq (call $path_open (i32.const 3) (i32.const 0) (i32.const 728) (i32.const 11)
                 (i32.const 8) (i64.const 64) (i64.const 0) (i32.const 0) (i32.const 620))
              (i32.const 0))
      (i32.const 42))
    (call $check (i32.eq (call $fd_fstat (i32.load (i32.const 620)) (i32.const 800)) (i32.const 0)) (i32.const 43))
    (call $check (i64.eq (i64.load (i32.const 832)) (i64.const 0)) (i32.const 44))
    ;; fd-filestat-set-size: grow the open file from 0 to 4 (zero filled) and
    ;; shrink it to 2, reading the size back through fd-filestat-get each time
    (call $check (i32.eq (call $fd_set_size (i32.load (i32.const 620)) (i64.const 4)) (i32.const 0)) (i32.const 53))
    (call $check (i32.eq (call $fd_fstat (i32.load (i32.const 620)) (i32.const 800)) (i32.const 0)) (i32.const 53))
    (call $check (i64.eq (i64.load (i32.const 832)) (i64.const 4)) (i32.const 53))
    (call $check (i32.eq (call $fd_set_size (i32.load (i32.const 620)) (i64.const 2)) (i32.const 0)) (i32.const 53))
    (call $check (i32.eq (call $fd_fstat (i32.load (i32.const 620)) (i32.const 800)) (i32.const 0)) (i32.const 53))
    (call $check (i64.eq (i64.load (i32.const 832)) (i64.const 2)) (i32.const 53))
    ;; the errno must name the condition: stdio has no size (ENOSYS 52), the
    ;; preopen is a directory (EISDIR 31), an fd that names no open file is
    ;; EBADF (8) - fd 63 is above the file range (4..11) and below the socket
    ;; range (64..)
    (call $check (i32.eq (call $fd_set_size (i32.const 1) (i64.const 0)) (i32.const 52)) (i32.const 55))
    (call $check (i32.eq (call $fd_set_size (i32.const 3) (i64.const 0)) (i32.const 31)) (i32.const 56))
    (call $check (i32.eq (call $fd_set_size (i32.const 63) (i64.const 0)) (i32.const 8)) (i32.const 57))
    (call $emit (i32.const 1600) (i32.const 15))
    (call $emit (i32.const 1620) (i32.const 21))
    (call $check (i32.eq (call $fd_close (i32.load (i32.const 620))) (i32.const 0)) (i32.const 45))
    (call $emit (i32.const 968) (i32.const 12))
    ;; unlink /tmp/p2b.txt -> 0, again -> ENOENT, unlink the dir -> EISDIR (31)
    (call $check (i32.eq (call $p_unlink (i32.const 3) (i32.const 728) (i32.const 11)) (i32.const 0)) (i32.const 46))
    (call $check (i32.eq (call $p_unlink (i32.const 3) (i32.const 728) (i32.const 11)) (i32.const 44)) (i32.const 47))
    (call $check (i32.eq (call $p_unlink (i32.const 3) (i32.const 700) (i32.const 8)) (i32.const 31)) (i32.const 48))
    (call $emit (i32.const 980) (i32.const 12))
    ;; rmdir /tmp/p2d while f.txt is inside -> ENOTEMPTY (55); unlink f.txt via
    ;; the dirfd, then rmdir -> 0; close the dirfd
    (call $check (i32.eq (call $p_rmdir (i32.const 3) (i32.const 700) (i32.const 8)) (i32.const 55)) (i32.const 49))
    (call $check (i32.eq (call $p_unlink (i32.load (i32.const 600)) (i32.const 708) (i32.const 5)) (i32.const 0)) (i32.const 50))
    (call $check (i32.eq (call $p_rmdir (i32.const 3) (i32.const 700) (i32.const 8)) (i32.const 0)) (i32.const 51))
    (call $check (i32.eq (call $fd_close (i32.load (i32.const 600))) (i32.const 0)) (i32.const 52))
    (call $emit (i32.const 992) (i32.const 11))
    (call $exit (i32.const 42))
  )
)
