-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitPunA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = x, y = y, z = z [}]}}
