-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithOptionalDeeplyNestedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Some [{] x = Some [{] y = Some [{] z = Some 1 [}] [}] [}]}}
