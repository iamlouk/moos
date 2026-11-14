-- RUN: %dhall --parse %lang/tests/parser/success/text/multilinePreserveCommentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"-- Hello}}
-- CHECK-NEXT: {{[{]- world -[}]}}
-- CHECK-NEXT: {{"}}
