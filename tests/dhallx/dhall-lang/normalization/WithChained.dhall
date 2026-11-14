-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithChainedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a = 1, b = 2, c = 3 [}]}}
