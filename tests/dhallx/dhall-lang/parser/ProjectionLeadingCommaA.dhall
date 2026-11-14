-- RUN: %dhall --parse %lang/tests/parser/success/unit/ProjectionLeadingCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{foo\.[{] x, y [}]}}
