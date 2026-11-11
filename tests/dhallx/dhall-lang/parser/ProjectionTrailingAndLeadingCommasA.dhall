-- RUN: %dhall --parse %lang/tests/parser/success/unit/ProjectionTrailingAndLeadingCommasA.dhall | FileCheck %s

-- CHECK: {{foo\.[{] x, y [}]}}
