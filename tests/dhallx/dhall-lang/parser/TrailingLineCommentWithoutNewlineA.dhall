-- RUN: %dhall --parse %lang/tests/parser/success/unit/TrailingLineCommentWithoutNewlineA.dhall | FileCheck %s

-- CHECK: {{1}}
