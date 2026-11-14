-- RUN: not %dhall --check %lang/tests/type-inference/failure/unit/Z.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
