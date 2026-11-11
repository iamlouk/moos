-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithChainedA.dhall | FileCheck %s

-- CHECK: {{[{] a = 1, b = 2, c = 3 [}]}}
