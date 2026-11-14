-- RUN: %dhall --parse %lang/tests/parser/success/quotedRecordLabelA.dhall | FileCheck %s

-- CHECK: {{[{] foo = 1,  = 2,   = 3 [}]}}
