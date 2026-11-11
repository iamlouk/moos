-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithOptionalNestedA.dhall | FileCheck %s

-- CHECK: {{[{] x = Some 1 [}]}}
