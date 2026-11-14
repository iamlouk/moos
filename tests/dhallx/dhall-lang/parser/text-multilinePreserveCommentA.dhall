-- RUN: %dhall --parse %lang/tests/parser/success/text/multilinePreserveCommentA.dhall | FileCheck %s

-- CHECK: {{"-- Hello}}
-- CHECK-NEXT: {{[{]- world -[}]}}
-- CHECK-NEXT: {{"}}
