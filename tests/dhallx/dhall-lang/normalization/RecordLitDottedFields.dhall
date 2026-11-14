-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitDottedFieldsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = [{] y = [{] z = True [}] [}] [}]}}
