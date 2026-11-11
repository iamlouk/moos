-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ToMapWithTypeA.dhall | FileCheck %s

-- CHECK: {{\[[{] mapKey = "bar", mapValue = 4 [}], [{] mapKey = "baz", mapValue = 9 [}], [{] mapKey = "foo", mapValue = 1 [}]\]}}
