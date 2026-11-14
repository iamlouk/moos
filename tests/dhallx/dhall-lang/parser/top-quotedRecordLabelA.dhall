-- RUN: %dhall --parse %lang/tests/parser/success/quotedRecordLabelA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] foo = 1,  = 2,   = 3 [}]}}
