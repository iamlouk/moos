"""Official wasmspec suite — one lit test per green core file.

Each enabled suite file is an (empty) marker in this directory named
exactly like the file under wasm/wasmspec/test/core/. A marker asserts
that the whole suite file runs GREEN (the driver's SUMMARY line must
report fail 0). Enable a newly-fixed file with `git add <name>.wast`,
disable by removing the marker — no other duplication: all the test
logic lives in this directory (lit.cfg.py wires it up).

wasm/build/test-moosk-wasm must be built first (`make wasm-tool`;
`make test` depends on it).
"""

import os

import lit.Test
import lit.formats
import lit.util


class WasmspecSuite(lit.formats.FileBasedTest):
    """Marker file -> runwast.py over core/<marker>, PASS iff fail 0."""

    def getTestsInDirectory(self, testSuite, path_in_suite, litConfig,
                            localConfig):
        source_path = testSuite.getSourcePath(path_in_suite)
        for filename in sorted(os.listdir(source_path)):
            filepath = os.path.join(source_path, filename)
            if not filename.endswith(".wast"):
                continue
            yield lit.Test.Test(
                testSuite, path_in_suite + (filename,), localConfig)

    def execute(self, test, litConfig):
        cfg = test.config
        wast = os.path.join(cfg.suite_core_dir, test.path_in_suite[-1])
        cmd = ["python3", cfg.suite_driver, "--tool", cfg.suite_tool]
        if getattr(cfg, "suite_backend", None):
            cmd += ["--backend", cfg.suite_backend]
        cmd.append(wast)
        try:
            out, err, exitCode = lit.util.executeCommand(
                cmd, timeout=litConfig.maxIndividualTestTime or 0,
                redirect_stderr=True)
        except lit.util.ExecuteCommandTimeoutException:
            return (lit.Test.TIMEOUT, "timed out: " + " ".join(cmd))
        output = out + err
        summary = ""
        fail = None
        for line in output.splitlines():
            if line.startswith("SUMMARY:"):
                summary = line
                for part in line.split(","):
                    if "fail" in part:
                        fail = int(part.split()[-1])
        if exitCode == 0 and fail == 0:
            return (lit.Test.PASS, summary)
        if exitCode == 2 and "tool not found" in output:
            return (lit.Test.UNRESOLVED,
                    output + "\n(run `make wasm-tool` first)")
        return (lit.Test.FAIL, output)
