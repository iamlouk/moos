-- RUN: not %dhall --check %lang/tests/type-inference/failure/unit/MistypedToMap1.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
