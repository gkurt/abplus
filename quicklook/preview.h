// The parts of the Quick Look preview.
#import <Foundation/Foundation.h>

// The page for a file, or nil and the reason why it can't be read.
NSData *ab_page(NSURL *file, NSError **error);

// Adds text to a page. All that comes from a file goes through here: it is escaped, bytes that
// aren't UTF-8 are replaced, and past `most` bytes it is cut.
void ab_escape(NSMutableData *page, const uint8_t *text, size_t len, size_t most);

// Adds text to a page as it is, for markup.
void ab_markup(NSMutableData *page, const char *markup);

// Adds the text of a source or config file with colours. `name` says which language it is.
void ab_colours(NSMutableData *page, const uint8_t *text, size_t len, NSString *name);
