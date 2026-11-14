-- RUN: %dhall --normalize %lang/tests/normalization/success/regression/ToMapQuotedFieldsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[[{] mapKey = "foo%bar", mapValue = 1 [}], [{] mapKey = "if", mapValue = 0 [}]\]}}
