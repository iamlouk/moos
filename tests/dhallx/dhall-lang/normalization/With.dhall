-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a = 1, b = 2 [}]}}
