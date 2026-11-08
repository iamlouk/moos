-- RUN: %dhall --parse %lang/tests/parser/success/unit/ProjectionLeadingCommaA.dhall | FileCheck %s

-- CHECK: {{foo\.[{] x, y [}]}}
