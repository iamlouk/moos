-- RUN: %dhall --parse %lang/tests/parser/success/unit/ProjectionTrailingCommaA.dhall | FileCheck %s

-- CHECK: {{foo\.[{] x, y [}]}}
