-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitPunDuplicateA.dhall | FileCheck %s

-- CHECK: {{[{] x = x, y = y, x = x [}]}}
