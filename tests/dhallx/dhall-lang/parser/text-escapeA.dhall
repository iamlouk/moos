-- RUN: %dhall --parse %lang/tests/parser/success/text/escapeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"\$[{]}}
-- CHECK-NEXT: {{''}}
-- CHECK-NEXT: {{\$}}
-- CHECK-NEXT: {{"}}
-- CHECK-NEXT: {{\\}}
-- CHECK-NEXT: {{"}}
