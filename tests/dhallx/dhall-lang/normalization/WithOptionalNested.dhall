-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithOptionalNestedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = Some 1 [}]}}
