-- RUN: %dhall --parse %lang/tests/parser/success/withQuestionMarkA.dhall | FileCheck %s

-- CHECK: {{Some 0 with \? = 1}}
