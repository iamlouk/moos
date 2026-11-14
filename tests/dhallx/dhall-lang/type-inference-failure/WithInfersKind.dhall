-- RUN: not %dhall --check %lang/tests/type-inference/failure/unit/WithInfersKind.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
