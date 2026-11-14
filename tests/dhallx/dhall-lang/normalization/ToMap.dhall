-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ToMapA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[[{] mapKey = "bar", mapValue = 4 [}], [{] mapKey = "baz", mapValue = 9 [}], [{] mapKey = "foo", mapValue = 1 [}]\]}}
