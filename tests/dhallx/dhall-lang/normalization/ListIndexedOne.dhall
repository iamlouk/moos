-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListIndexedOneA.dhall | FileCheck %s

-- CHECK: {{\[[{] index = 0, value = 1 [}]\]}}
