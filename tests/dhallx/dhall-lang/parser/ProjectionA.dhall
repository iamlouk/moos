-- RUN: %dhall --parse %lang/tests/parser/success/unit/ProjectionA.dhall | FileCheck %s

-- CHECK: {{r\.[{] x, y, z [}]}}
