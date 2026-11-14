-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/sortOperatorA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a = 1, b = 2 [}]}}
