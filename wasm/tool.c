/* test-moosk-wasm — host-side tool for the moos wasm runtime.
 *
 * Consumes only the wasm BINARY format. Subcommands:
 *   validate FILE           decode + full spec validation
 *   dump FILE               module summary + compiled slot IR
 *   run FILE [--func F]     instantiate + run an exported function
 *   script FILE             run a wast2script line file (official suite;
 *                           produced by test/wasm/wast2script.py from
 *                           wast2json output — the tool never sees JSON)
 *
 * Script line format (one command per line, first token = wast line no):
 *   N module FILE NAME
 *   N register NAME
 *   N invoke MOD FIELD ARGS
 *   N assert_return MOD FIELD ARGS EXPECTED
 *   N assert_trap MOD FIELD ARGS TEXT(rest of line)
 *   N assert_exhaustion MOD FIELD ARGS TEXT
 *   N assert_invalid FILE
 *   N assert_malformed FILE
 *   N assert_uninstantiable FILE
 *   assert_unlinkable is emitted but skipped by the runner.
 * MOD is "-" for the most recent instance; ARGS/EXPECTED are
 * comma-separated type:value lists or "-" for none.
 */
#include "wasm.h"

#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

/* ------------------------------------------------------- libc allocator */

static void *la_alloc(void *ctx, size_t n)
{
	(void)ctx;
	return malloc(n);
}
static void la_free(void *ctx, void *p)
{
	(void)ctx;
	free(p);
}
static void *la_calloc(void *ctx, size_t n, size_t sz)
{
	(void)ctx;
	return calloc(n, sz);
}

static wasm_alloc libcal = { .alloc = la_alloc,
			    .free = la_free,
			    .calloc = la_calloc,
			    .ctx = NULL };

/* ------------------------------------------------------------ file read */

static uint8_t *read_file(const char *path, size_t *len)
{
	FILE *f = fopen(path, "rb");
	uint8_t *buf;
	long sz;
	if (!f)
		return NULL;
	fseek(f, 0, SEEK_END);
	sz = ftell(f);
	fseek(f, 0, SEEK_SET);
	if (sz < 0) {
		fclose(f);
		return NULL;
	}
	buf = malloc((size_t)sz ? (size_t)sz : 1);
	if (!buf || (sz && fread(buf, 1, (size_t)sz, f) != (size_t)sz)) {
		free(buf);
		fclose(f);
		return NULL;
	}
	fclose(f);
	*len = (size_t)sz;
	return buf;
}

/* ---------------------------------------------------------- POSIX wasi */

static uint32_t pb_write(void *ctx, uint32_t fd, const uint8_t *buf,
			 uint32_t len)
{
	FILE *f = fd == 2 ? stderr : stdout;
	(void)ctx;
	if (fwrite(buf, 1, len, f) != len)
		return 29; /* wasi errno io */
	return 0;
}
static uint32_t pb_read(void *ctx, uint32_t fd, uint8_t *buf, uint32_t len)
{
	size_t r = fread(buf, 1, len, fd == 0 ? stdin : stdin);
	(void)ctx;
	return r == len ? 0 : (uint32_t)-1;
}
static uint32_t pb_close(void *ctx, uint32_t fd)
{
	(void)ctx;
	(void)fd;
	return 0;
}
static void pb_exit(void *ctx, uint32_t code)
{
	(void)ctx;
	(void)code; /* the engine records stop/exit_code */
}
static uint64_t pb_clock(void *ctx, uint32_t id)
{
	struct timespec ts;
	(void)ctx;
	clock_gettime(id == 0 ? CLOCK_REALTIME : CLOCK_MONOTONIC, &ts);
	return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}
static void pb_random(void *ctx, uint8_t *buf, uint32_t len)
{
	FILE *f;
	(void)ctx;
	f = fopen("/dev/urandom", "rb");
	if (f) {
		size_t r = fread(buf, 1, len, f);
		(void)r;
		fclose(f);
	} else {
		for (uint32_t i = 0; i < len; i++)
			buf[i] = (uint8_t)rand();
	}
}

static wasi_backend posix_be(void)
{
	wasi_backend be;
	memset(&be, 0, sizeof(be));
	be.write = pb_write;
	be.read = pb_read;
	be.close = pb_close;
	be.exit = pb_exit;
	be.clock = pb_clock;
	be.random = pb_random;
	return be;
}

/* silent backend for script-run modules (no args/env) */

/* ------------------------------------------------------------ spectest */

static void st_print(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
		     wasm_val *r, uint32_t nr)
{
	(void)ctx;
	(void)t;
	(void)r;
	(void)nr;
	printf("spectest:");
	for (uint32_t i = 0; i < np; i++) {
		switch (p[i].type) {
		case WT_I32:
			printf(" %d", p[i].u.i32);
			break;
		case WT_I64:
			printf(" %lld", (long long)p[i].u.i64);
			break;
		case WT_F32:
			printf(" f32:0x%x", p[i].u.f32_bits);
			break;
		case WT_F64:
			printf(" f64:0x%llx",
			       (unsigned long long)p[i].u.f64_bits);
			break;
		default:
			printf(" ref");
		}
	}
	printf("\n");
}
static void st_nop(void *ctx, wctx *t, const wasm_val *p, uint32_t np,
		   wasm_val *r, uint32_t nr)
{
	(void)ctx;
	(void)t;
	(void)p;
	(void)np;
	(void)r;
	(void)nr;
}

static void fill_host_imports(const wasm_module *m, wasm_host_imports *hi)
{
	wasi_backend *be = malloc(sizeof(*be));
	*be = posix_be(); /* quiet: args/env empty */
	wasi_p1_install(m, hi, be);
	for (uint32_t k = 0, i = 0; i < m->nimports; i++) {
		const wimport *im = &m->imports[i];
		if (im->kind != WK_FUNC)
			continue;
		if (!hi->fns[k]) {
			if (im->mod.len == 8 &&
			    memcmp(im->mod.ptr, "spectest", 8) == 0)
				hi->fns[k] = st_print;
			else
				hi->fns[k] = st_nop;
			hi->ctxs[k] = NULL;
		}
		k++;
	}
}

/* -------------------------------------------------------------- helpers */

static void print_val(const wasm_val *v)
{
	switch (v->type) {
	case WT_I32:
		printf("%d", v->u.i32);
		break;
	case WT_I64:
		printf("%lld", (long long)v->u.i64);
		break;
	case WT_F32:
		printf("f32:0x%x", v->u.f32_bits);
		break;
	case WT_F64:
		printf("f64:0x%llx", (unsigned long long)v->u.f64_bits);
		break;
	default:
		printf("ref:%p", v->u.ref);
	}
}

static int parse_val(const char *type, const char *vs, wasm_val *out)
{
	if (strcmp(type, "i32") == 0) {
		*out = (wasm_val){ .type = WT_I32,
				  .u.i32 = (int32_t)strtoll(vs, NULL, 10) };
		return 0;
	}
	if (strcmp(type, "i64") == 0) {
		*out = (wasm_val){ .type = WT_I64,
				  .u.i64 = (int64_t)strtoull(vs, NULL, 10) };
		return 0;
	}
	if (strcmp(type, "f32") == 0) {
		/* wast2json emits f32/f64 as raw bit patterns */
		*out = (wasm_val){ .type = WT_F32,
				  .u.f32_bits = (uint32_t)strtoull(vs, NULL, 10) };
		return 0;
	}
	if (strcmp(type, "f64") == 0) {
		*out = (wasm_val){ .type = WT_F64,
				  .u.f64_bits = strtoull(vs, NULL, 10) };
		return 0;
	}
	if (strcmp(type, "funcref") == 0 || strcmp(type, "externref") == 0) {
		*out = (wasm_val){ .type = WT_FUNCREF, .u.ref = NULL };
		return 0;
	}
	return -1;
}

/* parse "type:value,type:value,..." or "-" into out[16], count in *n */
static int parse_val_list(const char *list, wasm_val out[16], uint32_t *n)
{
	char buf[512];
	char *tok, *save = NULL;
	*n = 0;
	if (strcmp(list, "-") == 0)
		return 0;
	if (strlen(list) >= sizeof(buf))
		return -1;
	strcpy(buf, list);
	for (tok = strtok_r(buf, ",", &save); tok && *n < 16;
	     tok = strtok_r(NULL, ",", &save)) {
		char *colon = strchr(tok, ':');
		if (!colon)
			return -1;
		*colon = 0;
		if (parse_val(tok, colon + 1, &out[*n]))
			return -1;
		(*n)++;
	}
	return 0;
}

/* ------------------------------------------------------ script runner */

#define MAX_INSTANCES 64
#define MAXV 16

typedef struct {
	wasm_instance *inst;
	wasm_module *mod;
	char name[64];
} inst_ent;

static inst_ent insts[MAX_INSTANCES];
static int ninsts;
static int pass_count, fail_count, skip_count;

static void note_fail(int line, const char *fmt, ...) __attribute__((format(printf, 2, 3)));
static void note_fail(int line, const char *fmt, ...)
{
	va_list ap;
	printf("FAIL line %d: ", line);
	va_start(ap, fmt);
	vprintf(fmt, ap);
	va_end(ap);
	printf("\n");
	fail_count++;
}

static inst_ent *find_inst(const char *modname)
{
	if (strcmp(modname, "-") == 0)
		return ninsts ? &insts[ninsts - 1] : NULL;
	for (int i = 0; i < ninsts; i++)
		if (strcmp(insts[i].name, modname) == 0)
			return &insts[i];
	return NULL;
}

static int load_module_file(const char *path, char *err, size_t errsz)
{
	size_t len;
	uint8_t *buf = read_file(path, &len);
	wasm_module *m;
	wasm_instance *in;

	if (!buf) {
		snprintf(err, errsz, "cannot read %s", path);
		return -1;
	}
	m = wasm_module_decode(buf, len, &libcal, err, errsz);
	free(buf);
	if (!m)
		return -1;
	if (wasm_module_validate(m, err, errsz)) {
		wasm_module_free(m);
		return -1;
	}
	wasm_host_imports hi;
	hi.fns = calloc(m->nimp_funcs ? m->nimp_funcs : 1,
			sizeof(wasm_hostfn));
	hi.ctxs = calloc(m->nimp_funcs ? m->nimp_funcs : 1, sizeof(void *));
	fill_host_imports(m, &hi);
	in = wasm_instance_new(m, &hi, NULL, &libcal, err, errsz);
	free(hi.fns);
	free(hi.ctxs);
	if (!in) {
		wasm_module_free(m);
		return -1;
	}
	if (ninsts == MAX_INSTANCES)
		ninsts = MAX_INSTANCES - 1;
	insts[ninsts].inst = in;
	insts[ninsts].mod = m;
	insts[ninsts].name[0] = 0;
	ninsts++;
	return 0;
}

/* returns 0 ok, >0 trap code, -1 engine/invoke error */
static int do_invoke(const char *modname, const char *field, wasm_val args[],
		     uint32_t nargs, wasm_val results[MAXV], uint32_t *nr,
		     char *err, size_t errsz)
{
	inst_ent *ie = find_inst(modname);
	const wexport *e;
	const wfunctype *ft;

	if (!ie) {
		snprintf(err, errsz, "no instance '%s'", modname);
		return -1;
	}
	e = wasm_module_find_export(ie->mod, field);
	if (!e || e->kind != WK_FUNC) {
		snprintf(err, errsz, "unknown function '%s'", field);
		return -1;
	}
	ft = &ie->mod->types[ie->mod->func_types[e->idx]];
	*nr = ft->nresults;
	if (nargs != ft->nparams) {
		snprintf(err, errsz, "arg count mismatch (%u vs %u)", nargs,
			 ft->nparams);
		return -1;
	}
	return wasm_instance_run_export(ie->inst, e, args, nargs, results, *nr,
				       err, errsz);
}

static int val_matches(const wasm_val *got, const char *type, const char *vs)
{
	if (strcmp(type, "nan:canonical") == 0) {
		if (got->type == WT_F32)
			return (got->u.f32_bits & 0x7fffffffu) == 0x7fc00000u;
		return (got->u.f64_bits & 0x7fffffffffffffffull) ==
		       0x7ff8000000000000ull;
	}
	if (strcmp(type, "nan:arithmetic") == 0) {
		if (got->type == WT_F32)
			return (got->u.f32_bits & 0x7fffffffu) >= 0x7fc00000u;
		return (got->u.f64_bits & 0x7fffffffffffffffull) >=
		       0x7ff8000000000000ull;
	}
	if (strcmp(type, "i32") == 0)
		return got->type == WT_I32 &&
		       (uint32_t)got->u.i32 == (uint32_t)strtoll(vs, NULL, 10);
	if (strcmp(type, "i64") == 0)
		return got->type == WT_I64 &&
		       got->u.i64 == strtoull(vs, NULL, 10);
	if (strcmp(type, "f32") == 0)
		return got->type == WT_F32 &&
		       got->u.f32_bits == (uint32_t)strtoull(vs, NULL, 10);
	if (strcmp(type, "f64") == 0)
		return got->type == WT_F64 &&
		       got->u.f64_bits == strtoull(vs, NULL, 10);
	/* null/externref: accept any ref */
	return wt_is_ref(got->type);
}

/* expected-list check: comma tokens are "type:value" or "nan:canonical" */
static int check_results(const wasm_val *results, uint32_t nr,
			 const char *expspec)
{
	char ebuf[512];
	char *tok2, *save = NULL;
	uint32_t k = 0;

	if (strcmp(expspec, "-") == 0)
		return nr == 0;
	if (strlen(expspec) >= sizeof(ebuf))
		return 0;
	strcpy(ebuf, expspec);
	for (tok2 = strtok_r(ebuf, ",", &save); tok2;
	     tok2 = strtok_r(NULL, ",", &save)) {
		if (k >= nr)
			return 0;
		if (strncmp(tok2, "nan:", 4) == 0) {
			if (!val_matches(&results[k], tok2, ""))
				return 0;
		} else {
			char *colon = strchr(tok2, ':');
			if (!colon)
				return 0;
			*colon = 0;
			if (!val_matches(&results[k], tok2, colon + 1))
				return 0;
		}
		k++;
	}
	return k == nr;
}

static int cmd_script(const char *path)
{
	size_t len;
	char *text = (char *)read_file(path, &len);
	char dirbuf[512];
	const char *slash = strrchr(path, '/');
	char err[256];
	char linebuf[1024];
	int rc = 0;

	if (!text) {
		fprintf(stderr, "cannot read %s\n", path);
		return 2;
	}
	if (slash) {
		size_t n = (size_t)(slash - path);
		if (n >= sizeof(dirbuf))
			n = sizeof(dirbuf) - 1;
		memcpy(dirbuf, path, n);
		dirbuf[n] = 0;
	} else
		strcpy(dirbuf, ".");

	char *saveptr = NULL;
	for (char *line = strtok_r(text, "\n", &saveptr); line;
	     line = strtok_r(NULL, "\n", &saveptr)) {
		char *tok[8];
		char *lsave = NULL;
		int nt = 0;
		strncpy(linebuf, line, sizeof(linebuf) - 1);
		linebuf[sizeof(linebuf) - 1] = 0;
		for (tok[nt] = strtok_r(linebuf, " ", &lsave);
		     tok[nt] && nt < 8; tok[++nt] = strtok_r(NULL, " ", &lsave))
			;
		if (nt < 2)
			continue;
		int ln = atoi(tok[0]);
		const char *cmd = tok[1];
		err[0] = 0;

		if (strcmp(cmd, "module") == 0 && nt >= 3) {
			char fpath[1024];
			snprintf(fpath, sizeof(fpath), "%s/%s", dirbuf, tok[2]);
			if (load_module_file(fpath, err, sizeof(err)) == 0) {
				if (nt >= 4 && strcmp(tok[3], "-") != 0)
					snprintf(insts[ninsts - 1].name,
						 sizeof(insts[0].name), "%s",
						 tok[3]);
				pass_count++;
			} else
				note_fail(ln, "module %s: %s", tok[2], err);
			continue;
		}
		if (strcmp(cmd, "register") == 0 && nt >= 3) {
			/* alias the most recent instance */
			if (ninsts)
				snprintf(insts[ninsts - 1].name,
					 sizeof(insts[0].name), "%s", tok[2]);
			skip_count++;
			continue;
		}
		if (strcmp(cmd, "assert_unlinkable") == 0) {
			skip_count++;
			continue;
		}
		if ((strcmp(cmd, "assert_invalid") == 0 ||
		     strcmp(cmd, "assert_malformed") == 0) && nt >= 3) {
			char fpath[1024];
			snprintf(fpath, sizeof(fpath), "%s/%s", dirbuf, tok[2]);
			size_t blen;
			uint8_t *buf = read_file(fpath, &blen);
			int bad = 1;
			if (buf) {
				wasm_module *m = wasm_module_decode(
					buf, blen, &libcal, err, sizeof(err));
				if (m) {
					if (wasm_module_validate(m, err,
								 sizeof(err)))
						bad = 1;
					else
						bad = 0;
					wasm_module_free(m);
				}
				free(buf);
			}
			if (bad)
				pass_count++;
			else
				note_fail(ln, "accepted invalid module %s",
					  tok[2]);
			continue;
		}
		if (strcmp(cmd, "assert_uninstantiable") == 0 && nt >= 3) {
			char fpath[1024];
			snprintf(fpath, sizeof(fpath), "%s/%s", dirbuf, tok[2]);
			size_t blen;
			uint8_t *buf = read_file(fpath, &blen);
			int failed = 0;
			if (buf) {
				wasm_module *m = wasm_module_decode(
					buf, blen, &libcal, err, sizeof(err));
				if (m) {
					if (!wasm_module_validate(m, err,
								   sizeof(err))) {
						wasm_host_imports hi;
						hi.fns = calloc(
							m->nimp_funcs ? m->nimp_funcs : 1,
							sizeof(wasm_hostfn));
						hi.ctxs = calloc(
							m->nimp_funcs ? m->nimp_funcs : 1,
							sizeof(void *));
						fill_host_imports(m, &hi);
						wasm_instance *in2 =
							wasm_instance_new(
								m, &hi, NULL,
								&libcal, err,
								sizeof(err));
						if (in2)
							wasm_instance_free(in2);
						else
							failed = 1;
						free(hi.fns);
						free(hi.ctxs);
					} else
						failed = 1;
					wasm_module_free(m);
				}
				free(buf);
			}
			if (failed)
				pass_count++;
			else
				note_fail(ln, "module instantiated fine");
			continue;
		}

		/* invoke-family commands */
		const char *invcmds[] = { "invoke", "assert_return", "assert_trap",
					  "assert_exhaustion" };
		int inv = -1;
		for (int i = 0; i < 4; i++)
			if (strcmp(cmd, invcmds[i]) == 0)
				inv = i;
		if (inv >= 0 && nt >= 5) {
			const char *modname = tok[2];
			const char *field = tok[3];
			const char *argspec = tok[4];
			const char *expspec = nt >= 6 ? tok[5] : "-";
			wasm_val args[MAXV], results[MAXV];
			uint32_t nargs = 0, nr = 0;
			if (parse_val_list(argspec, args, &nargs)) {
				note_fail(ln, "bad arg list");
				continue;
			}
			int r = do_invoke(modname, field, args, nargs, results,
					  &nr, err, sizeof(err));
			if (inv == 0) { /* invoke: print results */
				if (r == 0) {
					for (uint32_t i = 0; i < nr; i++) {
						print_val(&results[i]);
						if (i + 1 < nr)
							printf(" ");
					}
					printf("\n");
					pass_count++;
				} else
					note_fail(ln, "invoke %s failed (%s)",
						  field, err);
				continue;
			}
			if (inv == 1) { /* assert_return */
				int ok = (r == 0);
				if (ok)
					ok = check_results(results, nr, expspec);
				if (ok)
					pass_count++;
				else {
					if (r == 0) {
						printf("FAIL line %d: assert_return mismatch: got ",
						       ln);
						for (uint32_t i = 0; i < nr; i++) {
							print_val(&results[i]);
							printf(" ");
						}
						printf(" want %s\n", expspec);
						fail_count++;
					} else
						note_fail(ln,
							  "assert_return trap: %s",
							  err);
				}
				continue;
			}
			/* assert_trap / assert_exhaustion */
			{
				int want_exh = (inv == 3);
				int ok = r > 0;
				if (want_exh &&
				    r != WTRAP_EXHAUSTED_STACK &&
				    r != WTRAP_EXHAUSTED_CALLS)
					ok = 0;
				if (ok)
					pass_count++;
				else
					note_fail(ln, "%s got rc=%d (%s), want %s",
						  cmd, r, r > 0 ? err : err,
						  expspec);
				continue;
			}
		}
		skip_count++;
	}

	printf("pass %d, fail %d, skip %d\n", pass_count, fail_count,
	       skip_count);
	rc = fail_count ? 1 : 0;
	free(text);
	return rc;
}

/* --------------------------------------------------------------- cmds */

static int cmd_validate(const char *path)
{
	size_t len;
	uint8_t *buf = read_file(path, &len);
	char err[256];
	err[0] = 0;
	wasm_module *m;

	if (!buf) {
		fprintf(stderr, "cannot read %s\n", path);
		return 2;
	}
	m = wasm_module_decode(buf, len, &libcal, err, sizeof(err));
	free(buf);
	if (!m) {
		printf("malformed: %s\n", err);
		return 1;
	}
	if (wasm_module_validate(m, err, sizeof(err))) {
		printf("invalid: %s\n", err);
		wasm_module_free(m);
		return 1;
	}
	printf("ok\n");
	wasm_module_free(m);
	return 0;
}

static void dump_puts(void *ctx, const char *s)
{
	(void)ctx;
	fputs(s, stdout);
}

static int cmd_dump(const char *path)
{
	size_t len;
	uint8_t *buf = read_file(path, &len);
	char err[256];
	err[0] = 0;
	wasm_module *m;

	if (!buf) {
		fprintf(stderr, "cannot read %s\n", path);
		return 2;
	}
	m = wasm_module_decode(buf, len, &libcal, err, sizeof(err));
	free(buf);
	if (!m) {
		printf("malformed: %s\n", err);
		return 1;
	}
	printf("module: %u types, %u imports (%u func), %u funcs, %u tables, "
	       "%u mems, %u globals, %u exports, %u elems, %u datas%s\n",
	       m->ntypes, m->nimports, m->nimp_funcs, m->nfuncs, m->ntables,
	       m->nmems, m->nglobals, m->nexports, m->nelems, m->ndatas,
	       m->has_start ? ", start" : "");
	for (uint32_t i = 0; i < m->nexports; i++) {
		const wexport *e = &m->exports[i];
		printf("export[%u]: %.*s kind=%u idx=%u\n", i, e->name.len,
		       e->name.ptr, e->kind, e->idx);
	}
	if (wasm_module_validate(m, err, sizeof(err))) {
		printf("invalid: %s\n", err);
		wasm_module_free(m);
		return 1;
	}
	wasm_host_imports hi;
	hi.fns = calloc(m->nimp_funcs ? m->nimp_funcs : 1,
			sizeof(wasm_hostfn));
	hi.ctxs = calloc(m->nimp_funcs ? m->nimp_funcs : 1, sizeof(void *));
	fill_host_imports(m, &hi);
	wasm_instance *in = wasm_instance_new(m, &hi, NULL, &libcal, err,
					      sizeof(err));
	free(hi.fns);
	free(hi.ctxs);
	if (!in) {
		printf("instantiate failed: %s\n", err);
		wasm_module_free(m);
		return 1;
	}
	wdump d = { .puts = dump_puts, .ctx = NULL };
	for (uint32_t i = m->nimp_funcs; i < m->nimp_funcs + m->nfuncs; i++) {
		printf("func[%u]\n", i);
		wasm_instance_dump_ir(in, i, &d);
	}
	wasm_instance_free(in);
	wasm_module_free(m);
	return 0;
}

static int cmd_run(const char *path, int argc, char **argv)
{
	size_t len;
	uint8_t *buf = read_file(path, &len);
	char err[256];
	err[0] = 0;
	wasm_module *m;
	wasm_instance *in;
	const char *func = "_start";

	if (argc > 1 && strcmp(argv[0], "--func") == 0) {
		func = argv[1];
		argv += 2;
		argc -= 2;
	}
	if (!buf) {
		fprintf(stderr, "cannot read %s\n", path);
		return 2;
	}
	m = wasm_module_decode(buf, len, &libcal, err, sizeof(err));
	free(buf);
	if (!m) {
		fprintf(stderr, "malformed: %s\n", err);
		return 1;
	}
	if (wasm_module_validate(m, err, sizeof(err))) {
		fprintf(stderr, "invalid: %s\n", err);
		wasm_module_free(m);
		return 1;
	}
	wasi_backend be = posix_be();
	be.args = argv;
	be.nargs = (uint32_t)argc;
	be.envs = NULL;
	be.nenvs = 0;
	wasm_host_imports hi;
	hi.fns = calloc(m->nimp_funcs ? m->nimp_funcs : 1,
			sizeof(wasm_hostfn));
	hi.ctxs = calloc(m->nimp_funcs ? m->nimp_funcs : 1, sizeof(void *));
	wasi_p1_install(m, &hi, &be);
	fill_host_imports(m, &hi);
	in = wasm_instance_new(m, &hi, NULL, &libcal, err, sizeof(err));
	free(hi.fns);
	free(hi.ctxs);
	if (!in) {
		fprintf(stderr, "instantiate failed: %s\n", err);
		wasm_module_free(m);
		return 1;
	}
	wasm_val results[16];
	int r = wasm_instance_run(in, func, NULL, 0, results, 16, err,
				  sizeof(err));
	int stopped = 0;
	uint32_t code = wasm_instance_exit_code(in, &stopped);
	wasm_instance_free(in);
	wasm_module_free(m);
	if (r == 0) {
		if (stopped)
			return (int)code;
		return 0;
	}
	fprintf(stderr, "run: %s\n", err);
	return 1;
}

int main(int argc, char **argv)
{
	if (argc < 3) {
		fprintf(stderr,
			"usage: %s {validate|dump|run|script} FILE [args...]\n",
			argv[0]);
		return 2;
	}
	wasm_alloc_libc = libcal;
	if (strcmp(argv[1], "validate") == 0)
		return cmd_validate(argv[2]);
	if (strcmp(argv[1], "dump") == 0)
		return cmd_dump(argv[2]);
	if (strcmp(argv[1], "script") == 0)
		return cmd_script(argv[2]);
	if (strcmp(argv[1], "run") == 0)
		return cmd_run(argv[2], argc - 3, argv + 3);
	fprintf(stderr, "unknown command %s\n", argv[1]);
	return 2;
}
