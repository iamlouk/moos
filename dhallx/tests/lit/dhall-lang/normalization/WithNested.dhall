-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithNestedA.dhall | FileCheck %s

-- CHECK: {{[{] a = [{] b = 1, c = 2 [}] [}]}}
