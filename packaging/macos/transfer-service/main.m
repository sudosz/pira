#import <AppKit/AppKit.h>

#include "launch.h"
#include <dispatch/dispatch.h>
#include <errno.h>
#include <sys/wait.h>

@interface PiraTransferService : NSObject
- (void)reviewFiles:(NSPasteboard *)pasteboard
           userData:(NSString *)userData
              error:(NSString *__autoreleasing *)error;
@end

@implementation PiraTransferService
- (void)reviewFiles:(NSPasteboard *)pasteboard
           userData:(NSString *)userData
              error:(NSString *__autoreleasing *)error {
    (void)userData;
    __attribute__((objc_precise_lifetime)) NSArray<NSURL *> *urls = [pasteboard readObjectsForClasses:@[NSURL.class]
        options:@{NSPasteboardURLReadingFileURLsOnlyKey: @YES}];

    if (urls.count == 0 || urls.count > PIRA_MAX_FINDER_FILES) {
        if (error) *error = @"Select 1–64 files in Finder and try again.";
        return;
    }

    const char *files[PIRA_MAX_FINDER_FILES];
    for (NSUInteger i = 0; i < urls.count; i++) {
        NSURL *url = urls[i];
        NSString *host = url.host;
        if (!url.isFileURL || (host.length && ![host isEqualToString:@"localhost"])) {
            if (error) *error = @"Pira Transfer accepts only local file URLs.";
            return;
        }
        files[i] = url.fileSystemRepresentation;
        if (files[i] == NULL || files[i][0] != '/') {
            if (error) *error = @"A selected item has no usable local file path.";
            return;
        }
    }

    __attribute__((objc_precise_lifetime)) NSString *desktop = [NSBundle.mainBundle objectForInfoDictionaryKey:@"PiraDesktopPath"];
    if (![desktop isKindOfClass:NSString.class]) {
        if (error) *error = @"Rebuild the service for your chosen Pira.app.";
        return;
    }
    pid_t child;
    int result = pira_spawn_review(desktop.fileSystemRepresentation, files, urls.count, &child);
    if (result != 0) {
        if (error) *error = result == E2BIG
            ? @"The selection is too large. Open it in smaller batches."
            : @"Pira could not be opened. Check that the configured Pira.app is still in place.";
        return;
    }
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        while (waitpid(child, NULL, 0) < 0 && errno == EINTR) {}
    });
}
@end

int main(void) {
    @autoreleasepool {
        __attribute__((objc_precise_lifetime)) PiraTransferService *provider = [PiraTransferService new];
        NSRegisterServicesProvider(provider, @"io.github.sudosz.pira.transfer-service");
        /* Keep the provider alive while Launch Services is servicing requests. */
        [[NSRunLoop currentRunLoop] run];
        (void)provider;
    }
    return 0;
}
