-- RUN: %dhall --parse %lang/tests/parser/success/mixedBlockLineCommentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
