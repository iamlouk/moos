/* kernel/quickjs/quickjs.cc — run-js: run a JavaScript file in KERNEL space
 * through the vendored QuickJS engine (deps/quickjs, quickjs-ng core only —
 * quickjs-libc.c is not used; the shared C shim kernel/c-shim/ provides the
 * libc surface instead). The vendored objects are built by kernel/duild.dhall on
 * rv64/arm64 (x86_64 is -mno-sse/-msoft-float and quickjs needs SSE regs for
 * double returns).
 *
 * Runtime model: JS runs synchronously in the invoking kernel task (the
 * shell), holding the BKL — QuickJS is single-threaded, so two run-js calls
 * can never overlap. The JS task's stack is sized by the dhall
 * limits.sched.js_task_stack_kib knob (bigger than the default task stack)
 * and caps recursion via JS_SetMaxStackSize (deep recursion throws
 * RangeError instead of smashing the stack).
 */
#include "quickjs.h"

/* C-linkage allocator symbols, defined in kernel/c-shim/libc.cc (they
 * forward to the moosk buddy allocator's C++-linkage entry points; including
 * alloc.hh here would clash with these) */
extern "C" {
void *malloc(size_t);
void free(void *);
void *calloc(size_t, size_t);
void *realloc(void *, size_t);
}

#include "config.hh"
#include "console.hh"
#include "hal.hh"
#include "moosk/moosk.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "syscall.hh"
#include "vfs.hh"

namespace moos {
namespace {

/* the JS runs in its OWN kernel task (fresh stack of
 * cfg::sched_js_task_stack_kib bytes, spawned via task_create_sized) rather
 * than in the shell's task, so the whole stack is available to the
 * interpreter; JS recursion is still capped below the real stack end
 * (deep recursion throws RangeError instead of smashing it) */
/* margin between the js task's stack size and the JS_SetMaxStackSize limit:
 * covers the buddy header below the block plus the frames already on the
 * stack when JS_SetMaxStackSize captures stack_top — the RangeError has to
 * trip before the real stack end */
#define JS_STACK_MARGIN (8 * 1024)
#define JS_MAX_FILE (256 * 1024)
#define JS_READ_CHUNK 1024 /* 9p caps reads at P9_CHUNK */

/* one in-flight run-js at a time (the wait below releases the BKL, so the
 * BKL alone does not serialize): the lock is held from before the js task is
 * spawned until it has finished */
static moos::sleep_lock g_js_lock("run-js");

struct js_run {
  struct console *con;
  const uint8_t *buf;
  size_t len;
  moosk::strref path;
  int rc = 1;
  bool done = false;
  struct waitq wq = {};
};
/* the in-flight run, set under g_js_lock before the js task is spawned and
 * read by the js task (which runs while the lock is held); plain static
 * because the js task reads it outside any annotated lock scope */
static struct js_run *g_js_run;

/* console of the in-flight run-js, read by the print global */
static struct console *g_js_con;

/* the QuickJS allocator over the moosk buddy heap (tracked by MOOSK_DEBUG) */
void *qjs_malloc(void *, size_t n) { return malloc(n); }
void *qjs_calloc(void *, size_t n, size_t m) { return calloc(n, m); }
void qjs_free(void *, void *p) { free(p); }
void *qjs_realloc(void *, void *p, size_t n) { return realloc(p, n); }
/* 0 = "unknown size": quickjs only uses this to skip a copy optimization */
size_t qjs_usable(const void *) { return 0; }

const JSMallocFunctions g_qjs_mf = {
    .js_calloc = qjs_calloc,
    .js_malloc = qjs_malloc,
    .js_free = qjs_free,
    .js_realloc = qjs_realloc,
    .js_malloc_usable_size = qjs_usable,
};

/* global print(...): one tx region for the whole line (console.hh) */
JSValue js_print(JSContext *ctx, JSValueConst, int argc, JSValueConst *argv) {
  struct console *con = g_js_con;
  moosk::guard<sleep_lock> g(&con->tx);
  for (int i = 0; i < argc; i++) {
    if (i)
      con_putc(con, ' ');
    size_t len = 0;
    const char *s = JS_ToCStringLen(ctx, &len, argv[i]);
    if (s) {
      con_puts(con, moosk::strref{s, (unsigned)len});
      JS_FreeCString(ctx, s);
    }
  }
  con_putc(con, '\n');
  return JS_UNDEFINED;
}

void report_exception(JSContext *ctx, struct console *con, moosk::strref path) {
  JSValue exc = JS_GetException(ctx);
  const char *s = JS_ToCString(ctx, exc);
  sh_printf(con, "run-js: %v: exception: %s\n", path.arg(), s ? s : "?");
  if (s)
    JS_FreeCString(ctx, s);
  JSValue stack = JS_GetPropertyStr(ctx, exc, "stack");
  if (!JS_IsException(stack) && !JS_IsUndefined(stack) && !JS_IsNull(stack)) {
    const char *ss = JS_ToCString(ctx, stack);
    if (ss) {
      sh_printf(con, "%s\n", ss);
      JS_FreeCString(ctx, ss);
    }
  }
  JS_FreeValue(ctx, stack);
  JS_FreeValue(ctx, exc);
}

bool js_done(void *ctx) { return ((struct js_run *)ctx)->done; }

/* the JS task body: fresh knob-sized stack, BKL held (kernel task) */
void js_task(struct task *) {
  struct js_run *r = g_js_run;
  /* cap JS recursion just below this task's own (knob-sized) stack */
  size_t stack_bytes = sched_current()->stack_size;
  if (stack_bytes <= JS_STACK_MARGIN)
    panic("run-js: js task stack %zu bytes <= JS_STACK_MARGIN %d\n",
          stack_bytes, (int)JS_STACK_MARGIN);
  JSRuntime *rt = JS_NewRuntime2(&g_qjs_mf, NULL);
  if (!rt) {
    sh_printf(r->con, "run-js: cannot create runtime\n");
    goto out;
  }
  JS_SetMaxStackSize(rt, stack_bytes - JS_STACK_MARGIN);
  {
    JSContext *ctx = JS_NewContext(rt);
    if (!ctx) {
      sh_printf(r->con, "run-js: cannot create context\n");
      JS_FreeRuntime(rt);
      goto out;
    }
    JSValue global = JS_GetGlobalObject(ctx);
    JS_SetPropertyStr(ctx, global, "print",
                      JS_NewCFunction(ctx, js_print, "print", 0));
    JS_FreeValue(ctx, global);

    /* JS_Eval's filename is a NUL-terminated C string (engine-internal
     * API, not a moosk API boundary) */
    char fname[256];
    size_t plen =
        r->path.size() < sizeof(fname) - 1 ? r->path.size() : sizeof(fname) - 1;
    memcpy(fname, r->path.data(), plen);
    fname[plen] = '\0';

    g_js_con = r->con;
    JSValue v =
        JS_Eval(ctx, (const char *)r->buf, r->len, fname, JS_EVAL_TYPE_GLOBAL);
    if (JS_IsException(v)) {
      report_exception(ctx, r->con, r->path);
    } else {
      if (!JS_IsUndefined(v)) {
        const char *s = JS_ToCString(ctx, v);
        if (s) {
          sh_printf(r->con, "run-js: %v => %s\n", r->path.arg(), s);
          JS_FreeCString(ctx, s);
        }
      }
      JS_FreeValue(ctx, v);
      /* drain promise jobs queued by the script */
      JSContext *jc = NULL;
      int jr;
      while ((jr = JS_ExecutePendingJob(rt, &jc)) > 0) {
      }
      if (jr < 0)
        report_exception(jc, r->con, r->path);
      else {
        sh_printf(r->con, "run-js: %v ok\n", r->path.arg());
        r->rc = 0;
      }
    }
    JS_FreeContext(ctx);
    JS_FreeRuntime(rt);
  }
out:
  /* flip the done flag under sched_lock (the wait pred runs under it), then
   * wake the waiting shell */
  hal::hal_irq_disable();
  {
    moosk::guard<moosk::spinlock> g(&sched_lock);
    r->done = true;
  }
  sched_wake_all(&r->wq);
  hal::hal_irq_enable();
}

} // namespace

SHELL_CMD("run-js", "run a JS file in kernel space (QuickJS)",
          [](struct console *con, int argc, const moosk::strref *argv) {
            if (argc < 2) {
              sh_printf(con, "usage: run-js <path.js>\n");
              return 1;
            }
            moosk::string abs;
            moosk::strref path;
            struct vfs_file f;
            struct vfs_stat st;
            uint8_t *buf = NULL;
            size_t total = 0;
            int f_open = 0;
            int rc = 1;
            struct js_run run = {};
            if (task_path(abs, argv[1]) < 0) {
              sh_printf(con, "run-js: bad path\n");
              return 1;
            }
            path = abs.ref();
            if (vfs_open(path, VFS_O_RDONLY, &f)) {
              sh_printf(con, "run-js: cannot open '%v'\n", path.arg());
              return 1;
            }
            f_open = 1;
            if (vfs_fstat(&f, &st) || st.size == 0 || st.size > JS_MAX_FILE) {
              sh_printf(con, "run-js: bad file size\n");
              goto out;
            }
            /* one byte MORE than the file: the vendored lexer reads
             * buf[input_len] before its buf_end check, so the byte past the
             * source must be a readable NUL (engine-internal buffer, not a
             * moosk API boundary) */
            buf = (uint8_t *)malloc((size_t)st.size + 1);
            if (!buf) {
              sh_printf(con, "run-js: out of memory\n");
              goto out;
            }
            while (total < (size_t)st.size) {
              size_t want = (size_t)st.size - total;
              if (want > JS_READ_CHUNK)
                want = JS_READ_CHUNK;
              long r = vfs_read(&f, buf + total, want, total);
              if (r <= 0)
                break;
              total += (size_t)r;
            }
            if (total != (size_t)st.size) {
              sh_printf(con, "run-js: short read\n");
              goto out;
            }
            buf[total] = 0;

            /* run the script in its own kernel task and wait for it */
            run.con = con;
            run.buf = buf;
            run.len = total;
            run.path = path;
            {
              moosk::guard<sleep_lock> g(&g_js_lock);
              g_js_run = &run;
              if (task_create_sized("js", js_task,
                                    (size_t)cfg::sched_js_task_stack_kib *
                                        1024) != 0) {
                g_js_run = NULL;
                sh_printf(con, "run-js: cannot spawn task\n");
                goto out;
              }
              /* sched_wait_until wants irqs off at the call site */
              hal::hal_irq_disable();
              sched_wait_until(&run.wq, js_done, &run);
              hal::hal_irq_enable();
              g_js_run = NULL;
            }
            rc = run.rc;

          out:
            if (f_open)
              vfs_close(&f);
            free(buf);
            return rc;
          });
} /* namespace moos */
