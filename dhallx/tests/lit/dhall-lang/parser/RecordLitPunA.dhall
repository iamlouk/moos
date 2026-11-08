-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitPunA.dhall | FileCheck %s

-- CHECK: {{[{] x = x, y = y, z = z [}]}}
