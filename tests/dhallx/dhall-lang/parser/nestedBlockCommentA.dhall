-- XFAIL: *
-- RUN: %dhall --parse %lang/tests/parser/success/nestedBlockCommentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{.*}}
