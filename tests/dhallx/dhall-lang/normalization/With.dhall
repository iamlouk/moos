-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithA.dhall | FileCheck %s

-- CHECK: {{[{] a = 1, b = 2 [}]}}
