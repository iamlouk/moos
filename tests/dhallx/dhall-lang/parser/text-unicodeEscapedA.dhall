-- RUN: %dhall --parse %lang/tests/parser/success/text/unicodeEscapedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"AℕB🨀CCD🕴E"F"}}
