-- RUN: %dhall --parse %lang/tests/parser/success/withQuestionMarkA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(Some 0\) with \? = 1}}
