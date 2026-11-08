-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithPriorityA.dhall | FileCheck %s

-- CHECK: {{[{] a = 3 [}]}}
