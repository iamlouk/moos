-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListIndexedOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[[{] index = 0, value = 1 [}]\]}}
