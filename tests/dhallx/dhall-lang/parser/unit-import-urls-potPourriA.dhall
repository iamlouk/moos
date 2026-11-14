-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/potPourriA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://-\._~%2C!\$&'\*\+;=:@0abc1--12a------a-a--a-0/foo\?/-\._~%2C!\$&'\*\+;=:@/\?}}
