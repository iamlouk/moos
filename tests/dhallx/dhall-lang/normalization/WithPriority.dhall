-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithPriorityA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a = 3 [}]}}
