-- RUN: %dhall --parse %lang/tests/parser/success/unit/ProjectionTrailingAndLeadingCommasA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{foo\.[{] x, y [}]}}
