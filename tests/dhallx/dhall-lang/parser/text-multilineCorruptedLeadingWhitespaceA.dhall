-- RUN: %dhall --parse %lang/tests/parser/success/text/multilineCorruptedLeadingWhitespaceA.dhall | FileCheck %s

-- CHECK: {{"hai}}
-- CHECK-NEXT: {{there}}
-- CHECK-NEXT: {{ok}}
-- CHECK-NEXT: {{"}}
