-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitDuplicatesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x\.y = 1, x\.z = 1 [}]}}
