-- RUN: %dhall --parse %lang/tests/parser/success/text/multilineMismatchedLeadingWhitespaceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"a}}
-- CHECK-NEXT: {{b}}
-- CHECK-NEXT: {{"}}
