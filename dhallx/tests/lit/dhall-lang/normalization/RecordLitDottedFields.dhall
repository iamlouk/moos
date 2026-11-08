-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitDottedFieldsA.dhall | FileCheck %s

-- CHECK: {{[{] x = [{] y = [{] z = True [}] [}] [}]}}
