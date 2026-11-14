-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitPunDuplicateA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = x, y = y, x = x [}]}}
