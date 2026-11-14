-- RUN: %dhall --parse %lang/tests/parser/success/text/escapeA.dhall | FileCheck %s

-- CHECK: {{"\$[{]}}
-- CHECK-NEXT: {{''}}
-- CHECK-NEXT: {{\$}}
-- CHECK-NEXT: {{"}}
-- CHECK-NEXT: {{\\}}
-- CHECK-NEXT: {{"}}
