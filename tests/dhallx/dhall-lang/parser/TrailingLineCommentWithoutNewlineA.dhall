-- RUN: %dhall --parse %lang/tests/parser/success/unit/TrailingLineCommentWithoutNewlineA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
