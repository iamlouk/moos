-- RUN: not %dhall --check %lang/tests/type-inference/failure/unit/SomeNotType.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
