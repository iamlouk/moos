-- RUN: %dhall --parse %lang/tests/parser/success/unit/ProjectionTrailingCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{foo\.[{] x, y [}]}}
