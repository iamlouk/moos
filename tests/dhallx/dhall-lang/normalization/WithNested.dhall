-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithNestedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a = [{] b = 1, c = 2 [}] [}]}}
