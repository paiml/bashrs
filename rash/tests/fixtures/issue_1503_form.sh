show() {
    level="$1"

        if [ "$level" -gt 3 ]; then
            echo 1
            return
        else
            echo 2
            return
        fi
}


# Main script begins
main() {
        count='4'
        case "$count" in
            1)
            rash_println one
            ;;
            *)
            rash_println many
            ;;
        esac
        if [ "$count" -gt 3 ]; then
            size='5'
        else
            size='6'
        fi
        rash_println "${size} $(show "$count")"
        _match_1="$count"
        if [ "$_match_1" -gt 3 ]; then
            rash_println "$_match_1"
        else
            rash_println few
        fi
        _match_2="$size"
        if [ "$_match_2" -gt 9 ]; then
            rash_println "$_match_2"
        else
            rash_println small
        fi
}

