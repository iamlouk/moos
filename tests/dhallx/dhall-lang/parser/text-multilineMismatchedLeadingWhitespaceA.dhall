-- RUN: %dhall --parse %lang/tests/parser/success/text/multilineMismatchedLeadingWhitespaceA.dhall | FileCheck %s

-- CHECK: {{"a}}
-- CHECK-NEXT: {{b}}
-- CHECK-NEXT: {{"}}
