-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitPunMixedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = x, y = 1, z = z, w\.a\.b = 2 [}]}}
