-- RUN: not %dhall --check %lang/tests/type-inference/failure/unit/WithNotRecord.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
