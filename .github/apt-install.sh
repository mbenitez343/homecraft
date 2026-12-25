#!/bin/sh
# apt-get install, for a runner whose mirror may stall: each try gets three
# minutes, and there are three.
for try in 1 2 3; do
    if sudo timeout 180 sh -c 'apt-get -o Acquire::Retries=3 update && apt-get install -y "$@"' sh "$@"; then
        exit 0
    fi
    echo "try $try did not finish"
    sleep 5
done
exit 1
