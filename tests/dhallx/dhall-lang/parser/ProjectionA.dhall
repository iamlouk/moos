-- RUN: %dhall --parse %lang/tests/parser/success/unit/ProjectionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{r\.[{] x, y, z [}]}}
