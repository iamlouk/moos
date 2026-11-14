-- RUN: %dhall --parse %lang/tests/parser/success/text/multilineCorruptedLeadingWhitespaceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"hai}}
-- CHECK-NEXT: {{there}}
-- CHECK-NEXT: {{ok}}
-- CHECK-NEXT: {{"}}
